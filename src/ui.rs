//! Drawing only. Every brick draws itself straight into the frame buffer and records its rect
//! in `hits` so the next mouse event can hit-test against exactly what is on screen.

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{
    cursor_row, cursor_visual_col, App, DiscoverHits, Glyphs, Harness, HitRects, LoadingSession,
    NoteAvailability, NoteConflictChoice, NoteConflictKind, NoteConflictPrompt, NoteConflictStage,
    NoteDiskContent, PromptInput, Scrollbar, SettingsPage, StorageButton,
};
use crate::appearance::{tint, BrickWeight, DetailPalette, Palette, Tone};
use crate::data::{Io, Status};
use crate::layout::Size;
use crate::session_view::WallMode;

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.playback_frame = None;
    app.poll_quit_retention();
    app.settle_zoom();
    app.ensure_layout_strips();
    app.invalidate_stale_session_search();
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
            draw_settings(frame, app, &mut hits);
        }
        if let Some(prompt) = &app.custom_shell {
            draw_custom_shell(frame, prompt, &palette, " Shell executable and arguments ");
        }
        if let Some(prompt) = &app.note_rename {
            draw_path_prompt(
                frame,
                &prompt.input,
                prompt.error.as_deref(),
                &palette,
                " Rename note ",
            );
        }
        if let Some(prompt) = &app.shell_rename {
            draw_path_prompt(
                frame,
                &prompt.input,
                prompt.error.as_deref(),
                &palette,
                " Rename shell ",
            );
        }
        if let Some(prompt) = &app.export_prompt {
            draw_export_prompt(frame, prompt, &palette);
        }
        if app.confirm_quit {
            draw_quit_confirmation(frame, app, &mut hits);
        }
        if app.pending_discard.is_some() {
            draw_discard_confirmation(frame, app);
        }
        if app.pending_terminal_replace.is_some() {
            draw_terminal_replace_confirmation(frame, app, &mut hits);
        }
        if app.note_conflict.is_some() {
            draw_note_conflict_prompt(frame, app, &mut hits);
        }
        app.clear_text_selection();
        app.hits = hits;
        return;
    }

    let timeline = app.playback().is_some() && app.show_timeline;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(u16::from(app.show_top_bar)),
            Constraint::Min(6), // the BSP tree: wall pane + whatever was split off it
            Constraint::Length(u16::from(app.show_shortcut_hints)),
            Constraint::Length(u16::from(timeline)),
            Constraint::Length(u16::from(app.show_bottom_bar)),
        ])
        .split(area);

    if app.show_top_bar {
        let button_width = 3.min(chunks[0].width);
        let header = Rect {
            width: chunks[0].width - button_width,
            ..chunks[0]
        };
        draw_header(frame, app, header, &mut hits);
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
    let workspace = app.workspace_area(tree_area);
    let panes = app.pane_areas(tree_area);
    let focused_id = app.win.layout.focus();
    for p in &panes {
        let focused = p.id == focused_id;
        draw_pane(frame, app, p.id, p.area, focused, &mut hits);
    }
    // Split lines still exist in the tree; they are simply not on screen while zoomed.
    hits.dividers = match zoomed {
        Some(_) => Vec::new(),
        None => app.win.layout.dividers(workspace),
    };
    if app.border_style == crate::appearance::BorderStyle::Modern {
        draw_modern_borders(frame, app, tree_area, &panes, &hits.dividers, &palette);
    } else {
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
    }
    if zoomed.is_some() {
        draw_zoom_badge(frame, workspace, &palette);
    }
    if app.show_shortcut_hints {
        draw_keys(frame, app, chunks[2]);
    }
    if timeline {
        draw_timeline(frame, app, chunks[3], &mut hits);
        app.playback_frame = app.playback().and_then(|p| p.frame_deadline());
    }
    if app.show_bottom_bar {
        draw_bottom_bar(frame, app, chunks[4], &mut hits);
    }
    if app.changes.diff.is_some() {
        draw_diff_popup(frame, app, &mut hits);
    }
    if app.detail_settings_menu.is_some() {
        draw_detail_settings_popup(frame, app, &palette, &mut hits);
    }
    if app.notepad_settings_menu.is_some() {
        draw_notepad_settings_popup(frame, app, &palette, &mut hits);
    }
    if app.settings_open {
        draw_settings(frame, app, &mut hits);
        hits.file_links.clear();
    }
    if let Some((id, anchor)) = app.tab_menu {
        let menu_rows = app.tab_menu_rows();
        let row_count = menu_rows.len();
        let height = row_count as u16 + 2;
        let width = 18;
        let shell_width = 22;
        let x = anchor
            .x
            .min(area.right().saturating_sub(width + shell_width));
        let y = anchor.bottom().min(area.bottom().saturating_sub(height));
        if hits.pane_rects.iter().any(|(pane, _)| *pane == id) {
            let popup = Rect::new(x, y, width, height);
            let rows = menu_rows
                .iter()
                .map(|row| Line::from(row.label.clone()))
                .collect::<Vec<_>>();
            frame.render_widget(Clear, popup);
            frame.render_widget(
                Paragraph::new(rows)
                    .block(Block::bordered().title(" Tab type "))
                    .style(Style::new().fg(Color::White).bg(palette.surface)),
                popup,
            );
            hits.tab_menu = Some(popup);
            let shell_row = menu_rows
                .iter()
                .position(|row| {
                    matches!(row.action, crate::app::TabMenuAction::Type(index)
                        if app
                            .tab_types_in(id)
                            .get(index)
                            .is_some_and(|(_, kind)| kind.is_none()))
                })
                .unwrap_or(0);
            let trigger = Rect::new(popup.right() - 4, popup.y + 1 + shell_row as u16, 3, 1);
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
            if let Some(menu) = &app.note_menu {
                let notes = app.saved_notes();
                let count = notes.len() + 1;
                let popup_height = (count as u16 + 2).min(area.height.saturating_sub(2)).max(3);
                let note_popup = Rect::new(
                    popup.right(),
                    (y + row_count as u16 + 1).min(area.bottom().saturating_sub(popup_height)),
                    38.min(area.right().saturating_sub(popup.right())),
                    popup_height,
                );
                let selected = menu.selected.min(count.saturating_sub(1));
                let visible = usize::from(popup_height.saturating_sub(2)).max(1);
                let first = (selected + 1).saturating_sub(visible);
                let rows = (0..count)
                    .skip(first)
                    .take(visible)
                    .map(|index| {
                        let label = if index == 0 {
                            " New note".to_owned()
                        } else {
                            format!(" {}", trunc(&notes[index - 1].title, 34))
                        };
                        let line = Line::from(label);
                        if index == selected {
                            line.style(Style::new().fg(palette.background).bg(palette.accent))
                        } else {
                            line
                        }
                    })
                    .collect::<Vec<_>>();
                frame.render_widget(Clear, note_popup);
                frame.render_widget(
                    Paragraph::new(rows)
                        .block(Block::bordered().title(" Notepad "))
                        .style(Style::new().fg(Color::White).bg(palette.surface)),
                    note_popup,
                );
                hits.note_menu = Some((note_popup, first));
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
                            (y + row_count as u16 + 2).min(area.bottom().saturating_sub(height)),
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
            hits.file_links.clear();
        }
    }
    if app.discover_menu.is_some() {
        draw_discover_popup(frame, app, area, &palette, &mut hits);
        hits.file_links.clear();
    }
    if app.detached_menu.is_some() {
        let selected = app.detached_menu.as_ref().map_or(0, |menu| menu.selected);
        let entries = app.detached_terminal_entries();
        if !entries.is_empty() {
            let selected = selected.min(entries.len() - 1);
            let anchor_rect = app.detached_menu.as_ref().and_then(|menu| menu.anchor);
            let available = if let Some(anchor) = anchor_rect {
                42u16.min(area.width.saturating_sub(anchor.x.saturating_sub(area.x)))
            } else {
                42u16.min(
                    area.right()
                        .saturating_sub(hits.tab_menu.map_or(area.x, |popup| popup.right())),
                )
            };
            if available >= 10 {
                let count = entries
                    .len()
                    .min(usize::from(area.height.saturating_sub(2)));
                let first = (selected + 1).saturating_sub(count);
                let height = count as u16 + 2;
                let position = if let Some(anchor) = anchor_rect {
                    Some((
                        anchor
                            .x
                            .min(area.right().saturating_sub(available))
                            .max(area.x),
                        anchor
                            .bottom()
                            .min(area.bottom().saturating_sub(height))
                            .max(area.y),
                    ))
                } else {
                    hits.tab_menu.map(|popup| {
                        (
                            popup.right(),
                            popup
                                .y
                                .min(area.bottom().saturating_sub(height))
                                .max(area.y),
                        )
                    })
                };
                if let Some((x, y)) = position {
                    let detached_popup = Rect::new(x, y, available, height);
                    let text_width = usize::from(available.saturating_sub(3));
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
                                line.style(Style::new().fg(palette.background).bg(palette.accent))
                            } else {
                                line
                            }
                        })
                        .collect::<Vec<_>>();
                    frame.render_widget(Clear, detached_popup);
                    frame.render_widget(
                        Paragraph::new(rows)
                            .block(Block::bordered().title(" Detached (Enter attach · x dismiss) "))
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
    }
    if let Some(prompt) = &app.custom_shell {
        draw_custom_shell(frame, prompt, &palette, " Shell executable and arguments ");
        hits.file_links.clear();
    }
    if let Some(prompt) = &app.note_rename {
        draw_path_prompt(
            frame,
            &prompt.input,
            prompt.error.as_deref(),
            &palette,
            " Rename note ",
        );
        hits.file_links.clear();
    }
    if let Some(prompt) = &app.shell_rename {
        draw_path_prompt(
            frame,
            &prompt.input,
            prompt.error.as_deref(),
            &palette,
            " Rename shell ",
        );
        hits.file_links.clear();
    }
    if let Some(prompt) = &app.export_prompt {
        draw_export_prompt(frame, prompt, &palette);
        hits.file_links.clear();
    }
    if app.session_search.is_some() {
        hits.file_links.clear();
    }
    if let Some(menu) = app.export_menu {
        let width = 24.min(area.width);
        let height = 4.min(area.height);
        let anchor = hits
            .export_buttons
            .iter()
            .find(|(pane, _)| *pane == menu.pane)
            .map(|(_, rect)| *rect);
        let x = anchor
            .map_or(area.right().saturating_sub(width), |rect| {
                rect.x.min(area.right().saturating_sub(width))
            })
            .max(area.x);
        let y = anchor
            .map_or(area.y + 1, |rect| {
                (rect.y + 1).min(area.bottom().saturating_sub(height))
            })
            .max(area.y);
        let popup = Rect::new(x, y, width, height);
        let kinds = [
            crate::export::SessionExportKind::Transcript,
            crate::export::SessionExportKind::Evidence,
        ];
        let rows = kinds
            .into_iter()
            .enumerate()
            .map(|(index, kind)| {
                let line = Line::from(format!(" {}", kind.label()));
                if index == menu.selected.min(kinds.len() - 1) {
                    line.style(Style::new().fg(palette.background).bg(palette.accent))
                } else {
                    line
                }
            })
            .collect::<Vec<_>>();
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(rows)
                .block(Block::bordered().title(" Export "))
                .style(Style::new().fg(Color::White).bg(palette.surface)),
            popup,
        );
        hits.export_menu = Some(popup);
        for (index, kind) in kinds.into_iter().enumerate() {
            let y = popup.y + 1 + index as u16;
            if y < popup.bottom().saturating_sub(1) {
                hits.export_menu_rows.push((
                    Rect::new(popup.x + 1, y, popup.width.saturating_sub(2), 1),
                    kind,
                ));
            }
        }
        hits.file_links.clear();
    }
    if let Some(menu) = app.notepad_paste_menu {
        let destinations = app.notepad_paste_destinations();
        let count = destinations.len();
        let width = destinations
            .iter()
            .map(|destination| UnicodeWidthStr::width(destination.label.as_str()))
            .max()
            .unwrap_or(12)
            .saturating_add(3)
            .clamp(18, 44) as u16;
        let width = width.min(area.width);
        let max_rows = usize::from(area.height.saturating_sub(4)).max(1);
        let visible = count.min(max_rows).max(1);
        let height = visible as u16 + 2;
        let anchor = hits
            .notepad_paste_selectors
            .iter()
            .find(|(pane, _)| *pane == menu.pane)
            .map(|(_, rect)| *rect);
        let x = anchor
            .map_or(area.right().saturating_sub(width), |rect| {
                rect.x.min(area.right().saturating_sub(width))
            })
            .max(area.x);
        let y = anchor
            .map_or(area.y + 1, |rect| {
                (rect.y + 1).min(area.bottom().saturating_sub(height))
            })
            .max(area.y);
        let popup = Rect::new(x, y, width, height);
        let selected = menu.selected.min(count.saturating_sub(1));
        let first = if count <= visible {
            0
        } else {
            (selected + 1).saturating_sub(visible)
        };
        let rows = if count == 0 {
            vec![Line::from(" No terminals")]
        } else {
            destinations
                .iter()
                .enumerate()
                .skip(first)
                .take(visible)
                .map(|(index, destination)| {
                    let label = trunc(&destination.label, usize::from(width.saturating_sub(4)));
                    let line = Line::from(format!(" {label}"));
                    if index == selected {
                        line.style(Style::new().fg(palette.background).bg(palette.accent))
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
        };
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(rows)
                .block(Block::bordered().title(" Paste to "))
                .style(Style::new().fg(Color::White).bg(palette.surface)),
            popup,
        );
        hits.notepad_paste_menu = Some((popup, first));
        for (offset, destination) in destinations.iter().skip(first).take(visible).enumerate() {
            let row_y = popup.y + 1 + offset as u16;
            if row_y < popup.bottom().saturating_sub(1) {
                hits.notepad_paste_menu_rows.push((
                    Rect::new(popup.x + 1, row_y, popup.width.saturating_sub(2), 1),
                    destination.shell,
                ));
            }
        }
        hits.file_links.clear();
    }
    if app.confirm_quit {
        draw_quit_confirmation(frame, app, &mut hits);
    }
    if app.pending_discard.is_some() {
        draw_discard_confirmation(frame, app);
    }
    if app.pending_terminal_replace.is_some() {
        draw_terminal_replace_confirmation(frame, app, &mut hits);
    }
    if app.note_conflict.is_some() {
        draw_note_conflict_prompt(frame, app, &mut hits);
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
    let mut clear_selection = false;
    if let Some(selection) = &mut app.selection {
        let blocked = app.settings_open
            || app.tab_menu.is_some()
            || app.layout_menu.is_some()
            || app.layout_name.is_some()
            || app.note_rename.is_some()
            || app.shell_rename.is_some()
            || app.custom_shell.is_some()
            || app.confirm_quit
            || app.pending_discard.is_some()
            || app.pending_terminal_replace.is_some()
            || app.note_conflict.is_some()
            || !hits.text_areas.contains(&selection.area);
        if blocked {
            clear_selection = true;
        } else {
            let valid = if selection.is_detail() {
                hits.detail_surfaces
                    .iter()
                    .rev()
                    .find(|surface| {
                        surface.pane == selection.area.pane && surface.kind == selection.area.kind
                    })
                    .is_some_and(|surface| selection.render_detail(frame.buffer_mut(), surface))
            } else {
                selection.render(frame.buffer_mut())
            };
            if !valid {
                clear_selection = true;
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
    }
    if clear_selection {
        app.clear_text_selection();
    } else if app.selection.as_ref().is_some_and(|selection| {
        selection.is_detail() && selection.detail_needs_text() && !selection.dragging
    }) {
        app.resolve_detail_selection_text(&hits.detail_surfaces);
    }
    app.sync_terminal_selection(&hits);
    app.hits = hits;
}

fn draw_discover_popup(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    palette: &Palette,
    hits: &mut HitRects,
) {
    let Some(menu) = &app.discover_menu else {
        return;
    };
    let discover_width = area.width.saturating_sub(2).clamp(10, 78);
    let row_capacity = usize::from(area.height.saturating_sub(6)).max(1);
    let selected = menu.selected.min(menu.matches.len().saturating_sub(1));
    let first = (selected + 1).saturating_sub(row_capacity);
    let visible = menu.matches.len().saturating_sub(first).min(row_capacity);
    let entry_rows = if menu.matches.is_empty() { 1 } else { visible };
    let height = (entry_rows + 5).min(usize::from(area.height)).max(1) as u16;
    let x = area.x + area.width.saturating_sub(discover_width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    let discover_popup = Rect::new(x, y, discover_width, height);
    let text_width = usize::from(discover_width.saturating_sub(3));
    let row_text_width = usize::from(discover_width.saturating_sub(5));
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
    let filter_line =
        Line::from(trunc(&filter_text, text_width)).style(Style::new().fg(palette.muted));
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
        for (offset, index) in menu.matches.iter().skip(first).take(entry_rows).enumerate() {
            let Some(entry) = entries.get(*index) else {
                continue;
            };
            let rounds = match entry.rounds {
                None => "unavailable".to_owned(),
                Some(1) => "1 round".to_owned(),
                Some(count) => format!("{count} rounds"),
            };
            let short_id = entry.short_id();
            let fixed = format!(" {short_id} ·  · {rounds}");
            let title_budget = row_text_width
                .saturating_sub(UnicodeWidthStr::width(fixed.as_str()))
                .min(40);
            let title = trunc(&entry.display_title(), title_budget);
            let label = format!(" {short_id} · {title} · {rounds}");
            let line = Line::from(trunc(&label, row_text_width));
            let position = first + offset;
            if position == selected {
                rows.push(line.style(Style::new().fg(palette.background).bg(palette.accent)));
            } else if menu.marked.contains(&position) {
                rows.push(
                    line.style(
                        Style::new()
                            .fg(palette.accent)
                            .bg(palette.raised)
                            .add_modifier(Modifier::BOLD),
                    ),
                );
            } else {
                rows.push(line);
            }
        }
    }
    frame.render_widget(Clear, discover_popup);
    let title = if menu.marked.is_empty() {
        format!(
            " Discover ({}) · {} ",
            menu.matches.len(),
            menu.harness.label()
        )
    } else {
        format!(
            " Discover ({}) · {} · {} selected ",
            menu.matches.len(),
            menu.harness.label(),
            menu.marked.len()
        )
    };
    frame.render_widget(
        Paragraph::new(rows)
            .block(Block::bordered().title(title))
            .style(Style::new().fg(Color::White).bg(palette.surface)),
        discover_popup,
    );
    let mut delete_buttons = Vec::new();
    let visible_entries = menu.matches.len().saturating_sub(first).min(entry_rows);
    for offset in 0..visible_entries {
        let rect = Rect::new(
            discover_popup.right().saturating_sub(2),
            rows_y + offset as u16,
            1,
            1,
        );
        frame.buffer_mut().set_stringn(
            rect.x,
            rect.y,
            "×",
            1,
            Style::new().fg(Color::LightRed).bg(palette.surface),
        );
        delete_buttons.push((first + offset, rect));
    }
    let actions_y = discover_popup.y + 3 + entry_rows as u16;
    let mut action_x = discover_popup.x + 1;
    let mut push_action = |frame: &mut ratatui::Frame, label: &str, style: Style| -> Rect {
        let rect = Rect::new(action_x, actions_y, label.chars().count() as u16, 1);
        frame
            .buffer_mut()
            .set_stringn(action_x, actions_y, label, label.chars().count(), style);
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
        delete_buttons,
        inspect: Some(inspect),
        follow: Some(follow),
        refresh: Some(refresh),
    });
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
        let title = match prompt.kind {
            crate::export::SessionExportKind::Transcript => " Export transcript Markdown ",
            crate::export::SessionExportKind::Evidence => " Export complete evidence Markdown ",
        };
        draw_path_prompt(
            frame,
            &prompt.input,
            prompt.error.as_deref(),
            palette,
            title,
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

fn draw_quit_confirmation(frame: &mut Frame, app: &mut App, hits: &mut HitRects) {
    let detached = app.detached_running_count();
    let notes = app.unsaved_notepad_count();
    let mut parts = Vec::new();
    if detached > 0 {
        parts.push(format!(
            "{detached} detached terminal{} running",
            if detached == 1 { "" } else { "s" }
        ));
    }
    if notes > 0 {
        parts.push(format!(
            "{notes} unsaved note{} · saved before quit",
            if notes == 1 { "" } else { "s" }
        ));
    }
    let screen = frame.area();
    let width = screen.width.min(80);
    let height = screen.height.min(7);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let palette = app.theme.palette();
    let style = Style::new().fg(Color::White).bg(palette.surface);
    frame.render_widget(Clear, area);
    let buttons = [
        (crate::app::QuitChoice::Detach, " Detach "),
        (crate::app::QuitChoice::Close, " Close "),
        (crate::app::QuitChoice::Cancel, " Cancel "),
    ];
    if width >= 40 && height >= 7 {
        frame.render_widget(Block::bordered().title(" Quit? ").style(style), area);
        let inner_width = width.saturating_sub(2);
        let summary = if parts.is_empty() {
            "Choose how to leave this workspace".to_owned()
        } else {
            parts.join(" · ")
        };
        frame.render_widget(
            Paragraph::new(summary)
                .style(style)
                .wrap(Wrap { trim: true }),
            Rect::new(area.x + 1, area.y + 1, inner_width, 1),
        );
        frame.render_widget(
            Paragraph::new("Detach leaves server and panes running · Close stops them")
                .style(style.fg(palette.muted))
                .wrap(Wrap { trim: true }),
            Rect::new(area.x + 1, area.y + 2, inner_width, 1),
        );
        let gap = 2u16;
        let total = buttons
            .iter()
            .map(|(_, label)| UnicodeWidthStr::width(*label) as u16)
            .sum::<u16>()
            + gap * (buttons.len() as u16 - 1);
        let mut x = area.x + width.saturating_sub(total) / 2;
        let y = area.y + 4;
        for (choice, label) in buttons {
            let button_width = UnicodeWidthStr::width(label) as u16;
            let rect = Rect::new(x, y, button_width, 1);
            let button_style = if choice == app.quit_focus {
                Style::new()
                    .fg(Color::Black)
                    .bg(palette.accent)
                    .add_modifier(Modifier::BOLD)
            } else {
                style
            };
            frame.render_widget(Paragraph::new(label).style(button_style), rect);
            hits.quit_buttons.push((choice, rect));
            x = x.saturating_add(button_width).saturating_add(gap);
        }
        frame.render_widget(
            Paragraph::new("Left/Right select · Enter confirm · Esc cancel")
                .style(style.fg(palette.muted)),
            Rect::new(area.x + 1, area.y + 5, inner_width, 1),
        );
    } else {
        let summary = if parts.is_empty() {
            "Quit?".to_owned()
        } else {
            format!("Quit? {}", parts.join(" · "))
        };
        frame.render_widget(
            Paragraph::new(format!("{summary}\n[Detach] [Close] [Cancel]"))
                .style(style)
                .wrap(Wrap { trim: true }),
            area,
        );
    }
}

fn draw_discard_confirmation(frame: &mut Frame, app: &mut App) {
    let message = match app.pending_discard {
        Some(crate::app::PendingDiscard::ClosePane { pane }) => {
            let count = app
                .win
                .tab_strip(pane)
                .into_iter()
                .flat_map(|strip| strip.tabs().iter())
                .filter(|tab| {
                    tab.kind() == crate::app::TabKind::Notepad && app.notepad_tab_dirty(tab.id())
                })
                .count();
            format!(
                "Close pane with {count} unsaved note{}? Enter/Y yes · N/Esc cancel",
                if count == 1 { "" } else { "s" }
            )
        }
        _ => "Discard unsaved note? Enter/Y yes · N/Esc cancel".to_owned(),
    };
    draw_confirmation(frame, app, &message, 76);
}

fn draw_terminal_replace_confirmation(frame: &mut Frame, app: &App, hits: &mut HitRects) {
    let screen = frame.area();
    let width = screen.width.min(58);
    let height = screen.height.min(7);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let palette = app.theme.palette();
    let style = Style::new().fg(Color::White).bg(palette.surface);
    frame.render_widget(Clear, area);
    if width >= 40 && height >= 7 {
        frame.render_widget(
            Block::bordered().title(" Replace terminal? ").style(style),
            area,
        );
        let message = Rect::new(area.x + 1, area.y + 1, width.saturating_sub(2), 1);
        frame.render_widget(
            Paragraph::new("The current terminal is still running.").style(style),
            message,
        );
        let buttons = [
            (crate::app::TerminalReplaceChoice::Terminate, " Terminate "),
            (
                crate::app::TerminalReplaceChoice::KeepRunning,
                " Keep running ",
            ),
            (crate::app::TerminalReplaceChoice::Cancel, " Cancel "),
        ];
        let gap = 2u16;
        let total = buttons
            .iter()
            .map(|(_, label)| UnicodeWidthStr::width(*label) as u16)
            .sum::<u16>()
            + gap * (buttons.len() as u16 - 1);
        let mut x = area.x + width.saturating_sub(total) / 2;
        let y = area.bottom().saturating_sub(2);
        let focus = app
            .pending_terminal_replace
            .as_ref()
            .map_or(crate::app::TerminalReplaceChoice::Cancel, |pending| {
                pending.focus
            });
        for (choice, label) in buttons {
            let button_width = UnicodeWidthStr::width(label) as u16;
            let rect = Rect::new(x, y, button_width, 1);
            let button_style = if choice == focus {
                Style::new()
                    .fg(Color::Black)
                    .bg(palette.accent)
                    .add_modifier(Modifier::BOLD)
            } else {
                style
            };
            frame.render_widget(Paragraph::new(label).style(button_style), rect);
            hits.terminal_replace_buttons.push((choice, rect));
            x = x.saturating_add(button_width).saturating_add(gap);
        }
    } else {
        let text =
            "Replace terminal? The current terminal is still running.\n[Terminate] [Keep running] [Cancel]";
        frame.render_widget(
            Paragraph::new(text).style(style).wrap(Wrap { trim: true }),
            area,
        );
    }
}

fn note_conflict_choice_label(
    prompt: &NoteConflictPrompt,
    choice: NoteConflictChoice,
) -> &'static str {
    match choice {
        NoteConflictChoice::SaveAsNew => "Save as new note",
        NoteConflictChoice::Overwrite => {
            if matches!(prompt.expected_disk, NoteDiskContent::Missing) {
                "Recreate original file"
            } else {
                "Overwrite external file"
            }
        }
        NoteConflictChoice::Reload => {
            if prompt.unavailable {
                "Retry load"
            } else if !prompt.reload_enabled() {
                "Reload (unavailable)"
            } else {
                "Reload from disk"
            }
        }
        NoteConflictChoice::Discard => "Discard and continue",
        NoteConflictChoice::Cancel => "Cancel",
    }
}

fn note_conflict_message(app: &App, prompt: &NoteConflictPrompt) -> String {
    let title = app
        .win
        .notepads
        .get(&prompt.tab)
        .map(|doc| doc.document().title.clone())
        .unwrap_or_else(|| "Notepad".into());
    let mut lines = Vec::new();
    if prompt.unavailable {
        let availability = app
            .win
            .notepads
            .get(&prompt.tab)
            .map(|doc| doc.document().availability.clone());
        match &availability {
            Some(NoteAvailability::InvalidUtf8) => lines.push(format!(
                "Note \"{title}\" is not valid UTF-8 and was not loaded."
            )),
            Some(NoteAvailability::Unreadable(error)) => {
                lines.push(format!("Note \"{title}\" exists but could not be read."));
                lines.push(error.clone());
            }
            Some(NoteAvailability::Missing) => lines.push(format!("Note \"{title}\" is missing.")),
            _ => lines.push(format!("Note \"{title}\" is unavailable.")),
        }
        if matches!(availability, Some(NoteAvailability::Missing)) {
            lines.push("No empty replacement was created.".into());
        } else {
            lines.push("The original file is preserved.".into());
        }
    } else {
        match prompt.stage {
            NoteConflictStage::Choose => {
                match &prompt.expected_disk {
                    NoteDiskContent::Missing => {
                        lines.push(format!("Note \"{title}\" was deleted outside gevh."))
                    }
                    NoteDiskContent::InvalidUtf8 { .. } => lines.push(format!(
                        "Note \"{title}\" changed outside gevh to invalid UTF-8."
                    )),
                    _ => lines.push(format!("Note \"{title}\" changed outside gevh.")),
                }
                lines.push("Both the external file and your editor content are preserved.".into());
                if !prompt.reload_enabled() {
                    lines.push(
                        "Reload is unavailable because no readable disk version exists.".into(),
                    );
                }
            }
            NoteConflictStage::ConfirmOverwrite => {
                if matches!(prompt.expected_disk, NoteDiskContent::Missing) {
                    lines.push(format!(
                        "Recreate \"{title}\" with the current editor content?"
                    ));
                    lines.push("The original file is currently absent.".into());
                } else {
                    lines.push(format!(
                        "Overwrite external changes to \"{title}\" with the current editor content?"
                    ));
                    lines.push("The external version will be replaced.".into());
                }
            }
            NoteConflictStage::ConfirmReload => {
                lines.push(format!(
                    "Discard unsaved editor content and reload \"{title}\" from disk?"
                ));
                lines.push("The current editor content and history will be replaced.".into());
            }
        }
    }
    if let Some(notice) = &prompt.notice {
        lines.push(String::new());
        lines.push(notice.clone());
    }
    if let Some(error) = &prompt.error {
        lines.push(String::new());
        lines.push(error.clone());
    }
    lines.join("\n")
}

fn draw_note_conflict_prompt(frame: &mut Frame, app: &App, hits: &mut HitRects) {
    let Some(prompt) = app.note_conflict.as_ref() else {
        return;
    };
    let screen = frame.area();
    let width = screen.width.min(72);
    let choices = prompt.all_choices();
    let desired_height = (choices.len() as u16 + 8).max(10);
    let height = screen.height.min(desired_height);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let palette = app.theme.palette();
    let style = Style::new().fg(Color::White).bg(palette.surface);
    let muted = style.fg(palette.muted);
    let title = if prompt.unavailable {
        " Note unavailable "
    } else {
        match prompt.stage {
            NoteConflictStage::Choose => " Resolve note conflict ",
            NoteConflictStage::ConfirmOverwrite => " Confirm overwrite ",
            NoteConflictStage::ConfirmReload => " Confirm reload ",
        }
    };
    frame.render_widget(Clear, area);
    if width < 24 || height < 6 {
        frame.render_widget(
            Paragraph::new(format!("{} · Esc cancel", title.trim()))
                .style(style)
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    frame.render_widget(Block::bordered().title(title).style(style), area);
    let inner_x = area.x + 1;
    let inner_y = area.y + 1;
    let inner_width = width.saturating_sub(2);
    let hint_height = 1;
    let message_height = height
        .saturating_sub(2 + choices.len() as u16 + hint_height)
        .max(1);
    let message = note_conflict_message(app, prompt);
    frame.render_widget(
        Paragraph::new(message)
            .style(style)
            .wrap(Wrap { trim: false }),
        Rect::new(inner_x, inner_y, inner_width, message_height),
    );
    let mut y = inner_y + message_height;
    for choice in choices {
        let enabled = prompt.choice_enabled(choice);
        let focused = prompt.focus == choice;
        let label = note_conflict_choice_label(prompt, choice);
        let button_style = if !enabled {
            muted
        } else if focused {
            Style::new()
                .fg(Color::Black)
                .bg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            style
        };
        let rect = Rect::new(inner_x, y, inner_width, 1);
        frame.render_widget(
            Paragraph::new(format!(" {label}")).style(button_style),
            rect,
        );
        if enabled {
            hits.note_conflict_buttons.push((choice, rect));
        }
        y = y.saturating_add(1);
    }
    let hint = if prompt.stage == NoteConflictStage::Choose {
        "Left/Right select · Enter confirm · Esc cancel"
    } else {
        "Left/Right select · Enter confirm · Y confirm · Esc cancel"
    };
    frame.render_widget(
        Paragraph::new(hint).style(muted),
        Rect::new(inner_x, area.bottom().saturating_sub(2), inner_width, 1),
    );
}

fn draw_confirmation(frame: &mut Frame, app: &App, message: &str, max_width: u16) {
    let screen = frame.area();
    let width = screen.width.min(max_width);
    let height = screen.height.min(3);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    let palette = app.theme.palette();
    let prompt =
        Paragraph::new(message.to_owned()).style(Style::new().fg(Color::White).bg(palette.surface));
    frame.render_widget(Clear, area);
    if width >= 40 && height == 3 {
        frame.render_widget(prompt.block(Block::bordered()), area);
    } else {
        frame.render_widget(prompt.wrap(Wrap { trim: true }), area);
    }
}

fn draw_settings(frame: &mut Frame, app: &App, hits: &mut HitRects) {
    let screen = frame.area();
    let width = screen.width.min(match app.settings_page {
        SettingsPage::Recording => 78,
        SettingsPage::DataStorage => 122,
        _ => 66,
    });
    let height = screen.height.min(match app.settings_page {
        SettingsPage::Shortcuts => 20,
        SettingsPage::Display => 8,
        SettingsPage::Theme => 10,
        SettingsPage::Recording => 8,
        SettingsPage::Session => 15,
        SettingsPage::Monitoring => 8,
        SettingsPage::DataStorage => 14,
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
            use crate::app::BorderColorField;
            let editing = |field: BorderColorField| {
                app.border_color_edit
                    .as_ref()
                    .filter(|edit| edit.field == field)
            };
            let value = |field: BorderColorField, color: Option<Color>| match editing(field) {
                Some(edit) => format!("{}▏", edit.input.text.iter().collect::<String>()),
                None => color
                    .and_then(crate::appearance::format_hex_color)
                    .unwrap_or_else(|| "default".into()),
            };
            let mut lines = vec![
                Line::from(format!(" 1 Color theme           {}", app.theme.label())),
                Line::from(format!(
                    " 2 Pane border style     {}",
                    app.border_style.label()
                )),
                Line::from(format!(
                    " 3 Focused border color  {}",
                    value(BorderColorField::Focused, app.border_focused_color)
                )),
                Line::from(format!(
                    " 4 Unfocused border color {}",
                    value(BorderColorField::Unfocused, app.border_unfocused_color)
                )),
                Line::from(vec![
                    Span::raw(" Preview "),
                    Span::styled(" Surface ", Style::new().bg(palette.background)),
                    Span::styled(" Accent ", Style::new().fg(Color::Black).bg(palette.accent)),
                    Span::styled(" Link ", Style::new().fg(palette.link)),
                ]),
            ];
            if let Some(error) = app
                .border_color_edit
                .as_ref()
                .and_then(|edit| edit.error.as_deref())
            {
                lines.push(Line::from(format!("   {error}")));
            }
            lines.extend(settings_navigation());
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
        SettingsPage::DataStorage => storage_settings(app, area, hits),
        SettingsPage::Editor => {
            let path = match &app.editor_path_edit {
                Some(input) => format!("{}▏", input.text.iter().collect::<String>()),
                None if app.editor_path.is_empty() => "(not set)".to_owned(),
                None => app.editor_path.clone(),
            };
            let lines = [
                Line::from(format!(
                    " 1 Open files with       {}",
                    app.editor_mode.label()
                )),
                Line::from(format!(" 2 Editor path           {path}")),
                Line::from("   The diff window's edit button opens files this way."),
                Line::from("   Saving a path switches to Custom; Esc cancels editing."),
            ]
            .into_iter()
            .chain(settings_navigation())
            .collect();
            (" Settings / Editor ".into(), lines)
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

fn storage_settings(app: &App, area: Rect, hits: &mut HitRects) -> (String, Vec<Line<'static>>) {
    use crate::app::StorageScanState;
    use crate::storage::{format_bytes, format_duration};

    let state = &app.storage_page;
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(12);
    let mut button_line = String::from(" [r] Refresh   [c] Clean Data");
    let mut buttons = vec![
        ("[r] Refresh", StorageButton::Refresh),
        ("[c] Clean Data", StorageButton::Clean),
    ];
    let mut help =
        String::from(" Only inactive gevh scratch artifacts under tests/runtime are deleted.");

    match &state.scan {
        StorageScanState::Ready(report) => {
            let root = match (&report.data_root, &report.data_root_error) {
                (Some(path), None) => format!(" Data root: {}", path.display()),
                (Some(path), Some(error)) => {
                    format!(" Data root: {} ({error})", path.display())
                }
                (None, Some(error)) => format!(" Data root: unavailable ({error})"),
                (None, None) => " Data root: unavailable".to_owned(),
            };
            lines.push(Line::from(root));
            lines.push(measured_line("AI session recordings", &report.ai_sessions));
            lines.push(measured_line(
                "Terminal recordings",
                &report.terminal_recordings,
            ));
            lines.push(measured_line(
                "gev scratch (read-only)",
                &report.gev_scratch,
            ));
            lines.push(measured_line("gevh scratch", &report.gevh_scratch));
            lines.push(Line::from(format!(
                " Retention:              {}",
                format_duration(report.retention)
            )));
            if let Some(confirming) = &state.confirming {
                let plural = if confirming.candidates == 1 { "" } else { "s" };
                lines.push(Line::from(format!(
                    " Confirm cleanup:       remove {} artifact{} · {}",
                    confirming.candidates,
                    plural,
                    format_bytes(confirming.bytes)
                )));
                lines.push(Line::from(
                    " Press Enter/Y or click Delete to confirm; N/Esc cancels.",
                ));
                button_line = String::from(" [Enter/Y] Delete   [N/Esc] Cancel");
                buttons = vec![
                    ("[Enter/Y] Delete", StorageButton::Confirm),
                    ("[N/Esc] Cancel", StorageButton::Cancel),
                ];
                help =
                    String::from(" No session, terminal, settings or gev scratch data is deleted.");
            } else if state.cleaning {
                lines.push(Line::from(" Cleaning inactive artifacts…"));
                lines.push(Line::from(
                    " Waiting for verified inactive artifacts to be removed.",
                ));
            } else {
                let plural = if report.preview.candidates == 1 {
                    ""
                } else {
                    "s"
                };
                let skipped_plural = if report.preview.skipped == 1 { "" } else { "s" };
                lines.push(Line::from(format!(
                    " Reclaimable:           {} artifact{} · {} · skipped {} item{}",
                    report.preview.candidates,
                    plural,
                    format_bytes(report.preview.bytes),
                    report.preview.skipped,
                    skipped_plural
                )));
                lines.push(Line::from(cleanup_detail_line(state)));
            }
            if state.cleaning {
                // Keep the default safety help while cleanup runs.
            } else if let Some(error) = state
                .last_cleanup
                .as_ref()
                .and_then(|cleanup| cleanup.errors.first())
            {
                help = format!(" Error: {error}");
            } else if state.message.is_some() {
                // Shown in cleanup_detail_line; keep help focused on safety.
            } else if let Some(error) = report.preview.errors.first() {
                help = format!(" Note: {error}");
            }
        }
        StorageScanState::Scanning => {
            lines.push(Line::from(" Data root: scanning…"));
            lines.push(Line::from(" AI session recordings  scanning…"));
            lines.push(Line::from(" Terminal recordings    scanning…"));
            lines.push(Line::from(" gev scratch (read-only) scanning…"));
            lines.push(Line::from(" gevh scratch           scanning…"));
            lines.push(Line::from(format!(
                " Retention:              {}",
                format_duration(crate::pty::retention::RETENTION_AGE)
            )));
            lines.push(Line::from(" Scanning storage…"));
            lines.push(Line::from(""));
        }
        StorageScanState::Idle => {
            lines.push(Line::from(" Data root: not scanned"));
            lines.push(Line::from(" AI session recordings  not scanned"));
            lines.push(Line::from(" Terminal recordings    not scanned"));
            lines.push(Line::from(" gev scratch (read-only) not scanned"));
            lines.push(Line::from(" gevh scratch           not scanned"));
            lines.push(Line::from(format!(
                " Retention:              {}",
                format_duration(crate::pty::retention::RETENTION_AGE)
            )));
            lines.push(Line::from(" Ready to scan."));
            lines.push(Line::from(""));
        }
        StorageScanState::Failed(error) => {
            lines.push(Line::from(" Data root: unavailable"));
            lines.push(Line::from(" AI session recordings  unavailable"));
            lines.push(Line::from(" Terminal recordings    unavailable"));
            lines.push(Line::from(" gev scratch (read-only) unavailable"));
            lines.push(Line::from(" gevh scratch           unavailable"));
            lines.push(Line::from(format!(
                " Retention:              {}",
                format_duration(crate::pty::retention::RETENTION_AGE)
            )));
            lines.push(Line::from(format!(" Scan failed: {error}")));
            lines.push(Line::from(""));
        }
    }
    // Keep fixed rows for controls/help/navigation even in non-ready states.
    while lines.len() < 8 {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(button_line.clone()));
    lines.push(Line::from(help));
    lines.push(Line::from(" Tab/Shift+Tab switch · Esc close"));

    let content_x = area.x.saturating_add(1);
    let content_width = area.width.saturating_sub(2);
    let button_row = area.y.saturating_add(1).saturating_add(9);
    let content_bottom = area.y.saturating_add(area.height.saturating_sub(1));
    if content_width > 0 && button_row < content_bottom {
        let max_x = content_x.saturating_add(content_width);
        for (label, action) in buttons {
            if let Some(byte_index) = button_line.find(label) {
                let offset = UnicodeWidthStr::width(&button_line[..byte_index]) as u16;
                let x = content_x.saturating_add(offset);
                let width = UnicodeWidthStr::width(label) as u16;
                if x < max_x && width > 0 {
                    let width = width.min(max_x - x);
                    hits.storage_buttons
                        .push((action, Rect::new(x, button_row, width, 1)));
                }
            }
        }
    }
    (" Settings / Data & Storage ".into(), lines)
}

fn measured_line(label: &str, measured: &crate::storage::Measured) -> Line<'static> {
    use crate::storage::format_bytes;
    let value = match (&measured.path, &measured.error) {
        (Some(path), None) => format!("{}  {}", format_bytes(measured.usage.bytes), path.display()),
        (Some(path), Some(error)) => format!(
            "{}  {}  ({error})",
            format_bytes(measured.usage.bytes),
            path.display()
        ),
        (None, Some(error)) => format!("unavailable ({error})"),
        (None, None) => "unavailable".to_owned(),
    };
    Line::from(format!(" {label:<23} {value}"))
}

fn cleanup_detail_line(state: &crate::app::StoragePageState) -> String {
    if let Some(report) = &state.last_cleanup {
        let removed_plural = if report.removed == 1 { "" } else { "s" };
        let skipped_plural = if report.skipped == 1 { "" } else { "s" };
        format!(
            " Last cleanup:           Removed {} artifact{} · reclaimed {} · skipped {} item{}",
            report.removed,
            removed_plural,
            crate::storage::format_bytes(report.reclaimed_bytes),
            report.skipped,
            skipped_plural
        )
    } else if let Some(message) = &state.message {
        format!(" Notice: {message}")
    } else {
        String::new()
    }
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

fn git_checkout_label(repository: &crate::session::Repository) -> Option<String> {
    if repository.branch.is_none() && !repository.detached && repository.head.is_none() {
        return None;
    }
    let mut parts = Vec::new();
    if repository.branch.is_some() || repository.detached {
        parts.push(repository.branch_label().to_owned());
    }
    if let Some(head) = repository.short_head() {
        parts.push(head);
    } else if !parts.is_empty() {
        parts.push("no commit".to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn draw_header(f: &mut Frame, app: &App, area: Rect, hits: &mut HitRects) {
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
    let suffix = (detached > 0).then(|| format!(" · {detached} detached"));
    let text = match &suffix {
        Some(suffix) => format!("{text}{suffix}"),
        None => text.to_owned(),
    };
    let metrics_area = Rect::new(area.x, area.y, area.width, area.height);
    let rendered = trunc(&text, width);
    if let Some(suffix) = suffix.as_deref() {
        if let Some(prefix) = rendered.strip_suffix(suffix) {
            let x = metrics_area.x + UnicodeWidthStr::width(prefix) as u16;
            let width = UnicodeWidthStr::width(suffix) as u16;
            if width > 0 && x.saturating_add(width) <= metrics_area.right() {
                hits.detached_indicator = Some(Rect::new(x, metrics_area.y, width, 1));
            }
        }
    }
    f.render_widget(Paragraph::new(rendered), metrics_area);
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
    let (mode, size) = {
        let view = app.win.views.get(view_id);
        (view.mode, view.size)
    };
    let in_context = mode.is_context();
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

    if let Some(loading) = record.and_then(|record| record.loading()) {
        if loading.should_show(std::time::Instant::now()) {
            draw_session_loading(frame, area, loading, &palette, bg, hits);
        }
        return;
    }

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
    if app.slots(view) == 0 && record.is_some_and(|record| record.snapshot().is_some()) {
        let message = if mode.is_turn() {
            "No turns identified"
        } else if mode.is_execution() {
            "No executions identified"
        } else {
            "No model rounds identified"
        };
        buf.set_stringn(
            area.x,
            area.y,
            message,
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
        if mode.is_context() {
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
                let tile = if mode.is_context() {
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
                } else if mode.is_turn() {
                    let projection = session.semantic_projection();
                    let Some(turn) = projection.turns.get(ev_idx) else {
                        debug_assert!(false, "wall geometry outlived its projection");
                        continue;
                    };
                    let status = match turn.state {
                        crate::session::TurnState::Completed => Status::Completed,
                        crate::session::TurnState::Failed => Status::Failed,
                        crate::session::TurnState::Interrupted => Status::Cancelled,
                        crate::session::TurnState::Open => Status::Running,
                    };
                    let total = turn.usage.total.or_else(|| {
                        turn.usage
                            .input
                            .zip(turn.usage.output)
                            .map(|(input, output)| input.saturating_add(output))
                    });
                    WallTile {
                        heat: (app.session_colors.profile
                            == crate::appearance::ColorProfile::Duration)
                            .then(|| {
                                app.session_colors
                                    .thresholds
                                    .color(turn.duration.map(|(duration, _)| duration))
                            }),
                        group: Some(ev_idx),
                        brick: (!turn.final_answers.is_empty()).then_some((
                            crate::data::Kind::Answer,
                            crate::appearance::Tone::Output,
                        )),
                        evidence: None,
                        status,
                        expensive: total.is_some_and(|n| n > crate::data::EXPENSIVE_TOKENS),
                    }
                } else if mode.is_execution() {
                    let projection = session.semantic_projection();
                    let Some(activity_index) = projection.execution_wall_activity(ev_idx) else {
                        debug_assert!(false, "wall geometry outlived its projection");
                        continue;
                    };
                    let Some(execution) = session
                        .access()
                        .execution(&session.activities[activity_index].id)
                    else {
                        debug_assert!(false, "projected execution is missing");
                        continue;
                    };
                    let view = execution.semantic();
                    WallTile {
                        heat: (app.session_colors.profile
                            == crate::appearance::ColorProfile::Duration)
                            .then(|| {
                                app.session_colors
                                    .thresholds
                                    .color(execution.duration().map(|(duration, _)| duration))
                            }),
                        group: Some(ev_idx),
                        brick: crate::execution::brick(&view.content),
                        evidence: None,
                        status: execution.status().into(),
                        expensive: false,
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
fn draw_session_loading(
    frame: &mut Frame,
    area: Rect,
    loading: &LoadingSession,
    palette: &Palette,
    bg: Color,
    hits: &mut HitRects,
) {
    let ink = palette.accent;
    let muted = palette.muted;
    let mut lines: Vec<Line> = Vec::new();
    if let Some(error) = loading.error() {
        lines.push(Line::from(Span::styled(
            loading.label(),
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
        for part in error.lines() {
            lines.push(Line::from(Span::styled(
                part.to_owned(),
                Style::new().fg(ink),
            )));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Check the recording file and adapter, then retry from Discover.",
            Style::new().fg(muted),
        )));
    } else if loading.cancelled() {
        lines.push(Line::from(Span::styled(
            loading.label(),
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Select the recording again to retry.",
            Style::new().fg(muted),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            loading.label(),
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
        let bar_w = usize::from(area.width.saturating_sub(6)).clamp(8, 28);
        let (mut bar, percent, bytes) = if let Some((processed, total)) = loading.progress() {
            let ratio = processed as f64 / total as f64;
            let cells = ratio * bar_w as f64;
            let filled = cells.floor() as usize;
            let frac = cells - filled as f64;
            let mut bar = String::new();
            bar.push_str(&"━".repeat(filled.min(bar_w)));
            if filled < bar_w {
                if frac >= 0.125 {
                    bar.push('╸');
                } else {
                    bar.push('─');
                }
                let used = filled + 1;
                if used < bar_w {
                    bar.push_str(&"─".repeat(bar_w - used));
                }
            }
            let mut pct = (processed.saturating_mul(100) / total) as usize;
            if processed < total && pct >= 100 {
                pct = 99;
            }
            (
                bar,
                Some(pct),
                Some(format!(
                    "{:.2} / {:.2} MB",
                    processed as f64 / (1024.0 * 1024.0),
                    total as f64 / (1024.0 * 1024.0)
                )),
            )
        } else {
            let elapsed = loading.registered_at.elapsed().as_millis() / 70;
            let segment = 4usize.min(bar_w);
            let span = bar_w + segment;
            let start = (elapsed as usize) % span;
            let mut bar = String::new();
            for i in 0..bar_w {
                let active = i >= start.saturating_sub(segment) && i < start;
                bar.push(if active { '━' } else { '─' });
            }
            (bar, None, None)
        };
        if let Some(pct) = percent {
            bar.push_str(&format!("  {pct}%"));
        }
        lines.push(Line::from(Span::styled(bar, Style::new().fg(ink))));
        if let Some(bytes) = bytes {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(bytes, Style::new().fg(muted))));
        }
    }
    let x = area.x + 2.min(area.width.saturating_sub(1));
    let width = area
        .width
        .saturating_sub(x.saturating_sub(area.x) + 1)
        .max(1);
    let text_width = usize::from(width).max(1);
    let height: u16 = lines
        .iter()
        .map(|line| line.width().max(1).div_ceil(text_width))
        .sum::<usize>()
        .try_into()
        .unwrap_or(u16::MAX);
    let y = area.y + area.height.saturating_sub(height) / 2;
    let rect = Rect::new(x, y, width, height.min(area.height));
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::new().fg(ink).bg(bg))
            .wrap(Wrap { trim: false }),
        rect,
    );
    hits.loading = Some(rect);
}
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
        reflow && !view.follow && !(view.mode.is_context() && view.context_panned) && was_visible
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
        _ if kind == crate::data::Kind::Answer && app.glyphs == Glyphs::Text => "A".into(),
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

/// Draw the emulator grid with the local pane's scrollbar and caret.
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
        tab.resize_for_view(body.width, body.height);
    }
    let crate::pty::ScreenSnapshot {
        lines,
        cursor,
        scrollback,
        history,
    } = tab.screen_snapshot();
    draw_terminal_cells(f, body, &lines, bg);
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
            if lines
                .get(row as usize)
                .and_then(|line| line.get(col as usize))
                .is_some_and(|cell| cell.wide_cont)
            {
                col = col.saturating_sub(1);
            }
            if lines
                .get(row as usize)
                .and_then(|line| line.get(col as usize))
                .is_some_and(|cell| !cell.selected)
            {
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

pub(crate) fn draw_terminal_cells(
    f: &mut Frame,
    area: Rect,
    lines: &[Vec<crate::pty::ScreenCell>],
    bg: Color,
) {
    let buffer = f.buffer_mut();
    buffer.set_style(area, Style::new().bg(bg));
    for (row, line) in lines.iter().take(usize::from(area.height)).enumerate() {
        let y = area.y + row as u16;
        for (col, cell) in line.iter().take(usize::from(area.width)).enumerate() {
            let width = if cell.wide { 2 } else { 1 };
            // Grid columns include continuations. Leave a wide glyph blank
            // when the visible area could only show half of it.
            if cell.wide_cont || col + width > usize::from(area.width) {
                continue;
            }
            let bg = cell.bg.filter(|&color| color != Color::Reset).unwrap_or(bg);
            let mut style = Style::new().fg(cell.fg).bg(bg).add_modifier(cell.modifiers);
            if cell.selected {
                style = style.add_modifier(Modifier::REVERSED);
            }
            buffer.set_stringn(area.x + col as u16, y, &cell.text, width, style);
        }
    }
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

fn palette_border_color(pane_bg: Color, focused: bool, palette: &Palette) -> Color {
    match (is_light(pane_bg), focused) {
        (true, true) => Color::Rgb(40, 46, 62),
        (true, false) => Color::Rgb(112, 119, 134),
        (false, true) => palette.border,
        (false, false) => palette.raised,
    }
}

fn pane_border_color(app: &App, pane_bg: Color, focused: bool, palette: &Palette) -> Color {
    let palette_fg = palette_border_color(pane_bg, focused, palette);
    if focused {
        app.border_focused_color.unwrap_or(palette_fg)
    } else {
        app.border_unfocused_color.unwrap_or(palette_fg)
    }
}

fn pane_background(app: &App, id: crate::bsp::PaneId, palette: &Palette) -> Color {
    let kind = app.kind_in(id);
    if matches!(
        kind,
        crate::app::pane::Kind::Wall | crate::app::pane::Kind::SessionTab(_)
    ) {
        app.session_colors.background().unwrap_or(palette.surface)
    } else {
        palette.background
    }
}

fn cell_on_pane_perimeter(rect: Rect, x: u16, y: u16) -> bool {
    if rect.width == 0 || rect.height == 0 {
        return false;
    }
    let left = rect.x.saturating_sub(1);
    let right = rect.right();
    let top = rect.y.saturating_sub(1);
    let bottom = rect.bottom();
    let vertical = (x == right || (rect.x > 0 && x == left)) && y >= top && y <= bottom;
    let horizontal = (y == bottom || (rect.y > 0 && y == top)) && x >= left && x <= right;
    vertical || horizontal
}

fn separator_glyph(up: bool, down: bool, left: bool, right: bool) -> &'static str {
    match (up, down, left, right) {
        (true, true, true, true) => "┼",
        (true, true, false, true) => "├",
        (true, true, true, false) => "┤",
        (true, false, true, true) => "┴",
        (false, true, true, true) => "┬",
        (true, false, false, true) => "└",
        (true, false, true, false) => "┘",
        (false, true, false, true) => "┌",
        (false, true, true, false) => "┐",
        (true, true, _, _) => "│",
        (_, _, true, true) => "─",
        (true, _, _, _) | (_, true, _, _) => "│",
        (_, _, true, _) | (_, _, _, true) => "─",
        _ => " ",
    }
}

/// Modern split panes have no pane box. The workspace gets one outer frame and the divider
/// cells become a single-cell separator grid with junctions; the focused pane's perimeter wins
/// shared cells and uses the focused color.
fn draw_modern_borders(
    f: &mut Frame,
    app: &App,
    outer: Rect,
    panes: &[crate::bsp::Pane],
    dividers: &[crate::bsp::Divider],
    palette: &Palette,
) {
    use std::collections::{HashMap, HashSet};

    // Clip every frame and separator segment to the workspace rectangle so no line can extend
    // past the corner cells, even if a divider rect reaches outside the visible workspace.
    let workspace = outer.intersection(f.area());
    if workspace.width == 0 || workspace.height == 0 {
        return;
    }
    let mut cells = HashSet::new();
    let add_cells = |rect: Rect, cells: &mut HashSet<(u16, u16)>| {
        let rect = rect.intersection(workspace);
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                cells.insert((x, y));
            }
        }
    };
    let last_x = workspace.right() - 1;
    let last_y = workspace.bottom() - 1;
    add_cells(
        Rect::new(workspace.x, workspace.y, workspace.width, 1),
        &mut cells,
    );
    add_cells(
        Rect::new(workspace.x, last_y, workspace.width, 1),
        &mut cells,
    );
    add_cells(
        Rect::new(workspace.x, workspace.y, 1, workspace.height),
        &mut cells,
    );
    add_cells(
        Rect::new(last_x, workspace.y, 1, workspace.height),
        &mut cells,
    );
    for divider in dividers {
        add_cells(divider.line, &mut cells);
    }
    if cells.is_empty() {
        return;
    }
    let colors: HashMap<crate::bsp::PaneId, (Color, Color)> = panes
        .iter()
        .map(|pane| {
            let bg = pane_background(app, pane.id, palette);
            (
                pane.id,
                (
                    pane_border_color(app, bg, true, palette),
                    pane_border_color(app, bg, false, palette),
                ),
            )
        })
        .collect();
    let focused_id = app.win.layout.focus();
    let focused_rect = panes
        .iter()
        .find(|pane| pane.id == focused_id)
        .map(|pane| pane.area);
    let focused_fg = colors.get(&focused_id).map_or_else(
        || pane_border_color(app, palette.background, true, palette),
        |color| color.0,
    );
    let fallback_unfocused = pane_border_color(app, palette.background, false, palette);
    for &(x, y) in &cells {
        let up = y.checked_sub(1).is_some_and(|ny| cells.contains(&(x, ny)));
        let down = y.checked_add(1).is_some_and(|ny| cells.contains(&(x, ny)));
        let left = x.checked_sub(1).is_some_and(|nx| cells.contains(&(nx, y)));
        let right = x.checked_add(1).is_some_and(|nx| cells.contains(&(nx, y)));
        let fg = if focused_rect.is_some_and(|rect| cell_on_pane_perimeter(rect, x, y)) {
            focused_fg
        } else {
            panes
                .iter()
                .filter(|pane| pane.id != focused_id)
                .find(|pane| cell_on_pane_perimeter(pane.area, x, y))
                .and_then(|pane| colors.get(&pane.id))
                .map_or(fallback_unfocused, |color| color.1)
        };
        f.buffer_mut().set_stringn(
            x,
            y,
            separator_glyph(up, down, left, right),
            1,
            Style::new().fg(fg).bg(palette.background),
        );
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
    let palette_border_fg = palette_border_color(pane_bg, focused, &palette);
    let border_fg = pane_border_color(app, pane_bg, focused, &palette);
    let inner = if app.border_style == crate::appearance::BorderStyle::Modern {
        f.buffer_mut().set_style(area, Style::new().bg(pane_bg));
        area
    } else {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(border_fg))
            .style(Style::new().bg(pane_bg));
        let inner = block.inner(area);
        f.render_widget(block, area);
        inner
    };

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
                            format!(" {FILE_GLYPH} {count} ")
                        } else if inner.width < 60 {
                            // Narrow panes: glyph only, so the tab row keeps
                            // room for the wall mode controls.
                            format!(" {FILE_GLYPH} ")
                        } else {
                            " Changes ".to_owned()
                        }
                    }
                    TabKind::Notepad => {
                        let title = app.notepad_tab_title(tab.id()).unwrap_or("Notepad");
                        if app.notepad_tab_dirty(tab.id()) {
                            format!(" {title}* ")
                        } else {
                            format!(" {title} ")
                        }
                    }
                    TabKind::Shell(shell) => match app.terminal_title(shell) {
                        Some(title) => format!(" {title} "),
                        None => continue,
                    },
                };
                let supported = app.supports_tab_in(id, tab_kind);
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
                } else if matches!(tab.kind(), TabKind::Changes) && app.changes_count() > 0 {
                    Style::new().fg(CHANGES_ORANGE).add_modifier(Modifier::BOLD)
                } else if light_pane {
                    Style::new().fg(palette_border_fg)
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
                let modes = WallMode::ALL;
                let width_of = |labels: &[&str]| {
                    labels.iter().map(|label| label.len()).sum::<usize>()
                        + labels.len().saturating_sub(1) * 3
                };
                let full: Vec<&str> = modes.into_iter().map(WallMode::label).collect();
                let short: Vec<&str> = modes.into_iter().map(WallMode::short_label).collect();
                let tiny: Vec<&str> = modes.into_iter().map(WallMode::initial).collect();
                let labels = if usize::from(room) >= width_of(&full) {
                    full
                } else if usize::from(room) >= width_of(&short) {
                    short
                } else {
                    tiny
                };
                let width = width_of(&labels) as u16;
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
                    palette_border_fg
                } else {
                    palette.border
                });
                let active_mode = app.win.views.get(view).mode;
                let mut spans = Vec::new();
                let mut label_x = button.x;
                for (index, (mode, label)) in modes.into_iter().zip(labels).enumerate() {
                    if index > 0 {
                        spans.push(Span::styled(" / ", inactive));
                        label_x = label_x.saturating_add(3);
                    }
                    spans.push(Span::styled(
                        label,
                        if mode == active_mode {
                            active
                        } else {
                            inactive
                        },
                    ));
                    let label_width = label.len() as u16;
                    hits.mode_buttons.push((
                        id,
                        Rect::new(label_x, button.y, label_width, 1),
                        mode,
                    ));
                    label_x = label_x.saturating_add(label_width);
                }
                f.render_widget(Paragraph::new(Line::from(spans)), button);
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
        Kind::Detail => {
            let mut rect = Rect::new(
                body.x,
                body.y + 1,
                body.width,
                body.height.saturating_sub(1),
            );
            if app.search_bar_pane() == Some(id) && rect.height > 0 {
                rect.height = rect.height.saturating_sub(1);
            }
            rect
        }
        Kind::System => Rect::new(body.x + 2, body.y, body.width - 2, 1),
        Kind::Shell(_) => Rect::new(body.x, body.y, body.width - 1, body.height),
        Kind::Empty | Kind::Notepad | Kind::Changes => Rect::default(),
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
        crate::app::pane::Kind::Notepad | crate::app::pane::Kind::Empty => {
            draw_notepad(f, app, id, body, term_bg, palette, kind, hits);
        }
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
        && !matches!(kind, Kind::Empty | Kind::Notepad | Kind::Changes)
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

#[allow(clippy::too_many_arguments)]
fn draw_notepad(
    f: &mut Frame,
    app: &mut App,
    pane: crate::bsp::PaneId,
    body: Rect,
    bg: Color,
    palette: Palette,
    kind: crate::app::pane::Kind,
    hits: &mut HitRects,
) {
    let active_sessions = app
        .win
        .views
        .ids()
        .any(|view| app.win.views.get(view).session.is_some());
    let paste_destinations = app.notepad_paste_destinations();
    let paste_target = app.notepad_selected_paste_target();
    let paste_target_unavailable = app.notepad_paste_target_unavailable();
    let paste_menu_open = app.notepad_paste_menu.is_some_and(|menu| menu.pane == pane);
    let notepad_settings_open = app
        .notepad_settings_menu
        .as_ref()
        .is_some_and(|menu| menu.pane == pane);
    let show_line_numbers = app.notepad_settings.line_numbers;
    let Some(doc) = app.active_notepad_for_draw(pane) else {
        return;
    };
    let header_height = u16::from(body.height >= 2);
    if header_height > 0 {
        let (label, dirty) = match kind {
            crate::app::pane::Kind::Notepad => {
                let document = doc.document();
                let status = if document.conflict {
                    match document.conflict_kind {
                        NoteConflictKind::Deleted => " · external deletion · unsaved",
                        _ => " · external change · unsaved",
                    }
                } else if document.save_error.is_some() {
                    " · save failed · unsaved"
                } else {
                    match &document.availability {
                        NoteAvailability::InvalidUtf8 => " · invalid UTF-8 · unavailable",
                        NoteAvailability::Unreadable(_) => " · unreadable · unavailable",
                        NoteAvailability::Missing if doc.is_dirty() => " · missing · unsaved",
                        NoteAvailability::Missing => " · missing",
                        _ if doc.is_dirty() => " · unsaved",
                        _ if document.saved_digest.is_some() => " · saved",
                        _ => "",
                    }
                };
                (
                    format!(" {}{status}", document.title),
                    document.conflict
                        || document.save_error.is_some()
                        || doc.is_dirty()
                        || doc.is_unavailable(),
                )
            }
            _ => {
                if active_sessions {
                    (" Notepad · blank".to_owned(), false)
                } else {
                    (" Notepad · No active sessions".to_owned(), false)
                }
            }
        };
        let paste_enabled = paste_target.is_some() && !doc.text().is_empty();
        let paste_label = " Paste ";
        let paste_width = UnicodeWidthStr::width(paste_label) as u16;
        let (target_label, compact_target_label) = if paste_target_unavailable {
            (
                " Destination unavailable ▾ ".to_owned(),
                "Unavailable ▾".to_owned(),
            )
        } else if let Some(shell) = paste_target {
            let name = paste_destinations
                .iter()
                .find(|destination| destination.shell == shell)
                .map_or("terminal", |destination| destination.label.as_str());
            (format!(" To: {name} ▾ "), format!("{name} ▾"))
        } else if paste_destinations.is_empty() {
            (" No terminal ▾ ".to_owned(), "No terminal ▾".to_owned())
        } else {
            (" Select terminal ▾ ".to_owned(), "Select ▾".to_owned())
        };
        let settings_label = "\u{f1de}";
        let settings_width = UnicodeWidthStr::width(settings_label) as u16;
        const HEADER_BUTTON_GAP: u16 = 2;
        let title_width = UnicodeWidthStr::width(label.as_str()) as u16;
        let mut controls_left = body.right();
        if body.width >= paste_width {
            let paste = Rect::new(body.right() - paste_width, body.y, paste_width, 1);
            let show_settings = settings_width > 0 && body.width >= 12;
            let base_controls = paste_width
                + 1
                + if show_settings {
                    HEADER_BUTTON_GAP + settings_width
                } else {
                    0
                };
            let content_width = body.width.saturating_sub(base_controls);
            let selector_text = if content_width >= 2 {
                let keep_full_title = title_width.saturating_add(2) <= content_width;
                let selector_room = if keep_full_title {
                    content_width.saturating_sub(title_width + 1)
                } else {
                    content_width.saturating_sub(2)
                };
                if selector_room == 0 {
                    String::new()
                } else if UnicodeWidthStr::width(target_label.as_str()) as u16 <= selector_room {
                    target_label
                } else if UnicodeWidthStr::width(compact_target_label.as_str()) as u16
                    <= selector_room
                {
                    compact_target_label
                } else if selector_room <= 2 {
                    "▾".to_owned()
                } else {
                    trunc(&compact_target_label, usize::from(selector_room))
                }
            } else {
                String::new()
            };
            let selector_width = UnicodeWidthStr::width(selector_text.as_str()) as u16;
            if selector_width > 0 {
                let selector = Rect::new(
                    paste.x.saturating_sub(1 + selector_width),
                    body.y,
                    selector_width,
                    1,
                );
                let selector_style = if paste_target.is_some() {
                    Style::new().fg(palette.accent).bg(bg)
                } else {
                    Style::new().fg(palette.muted).bg(bg)
                };
                let selector_style = if paste_menu_open {
                    selector_style.add_modifier(Modifier::BOLD)
                } else {
                    selector_style
                };
                f.buffer_mut().set_stringn(
                    selector.x,
                    selector.y,
                    &selector_text,
                    usize::from(selector.width),
                    selector_style,
                );
                hits.notepad_paste_selectors.push((pane, selector));
                controls_left = selector.x;
            } else {
                controls_left = paste.x;
            }
            let paste_style = if paste_enabled {
                Style::new()
                    .fg(palette.accent)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(palette.muted).bg(bg)
            };
            f.buffer_mut().set_stringn(
                paste.x,
                paste.y,
                paste_label,
                usize::from(paste.width),
                paste_style,
            );
            if paste_enabled {
                hits.notepad_paste_buttons.push((pane, paste));
            }
            if show_settings {
                let settings_button = Rect::new(
                    controls_left.saturating_sub(HEADER_BUTTON_GAP + settings_width),
                    body.y,
                    settings_width,
                    1,
                );
                let style = if notepad_settings_open {
                    Style::new()
                        .fg(palette.accent)
                        .bg(bg)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(palette.muted).bg(bg)
                };
                f.buffer_mut().set_stringn(
                    settings_button.x,
                    settings_button.y,
                    settings_label,
                    usize::from(settings_width),
                    style,
                );
                hits.notepad_settings_buttons.push((pane, settings_button));
                controls_left = settings_button.x;
            }
        }
        let title_limit = if controls_left < body.right() {
            controls_left.saturating_sub(body.x).saturating_sub(1)
        } else {
            body.width
        };
        if title_limit > 0 {
            let style = Style::new()
                .fg(if dirty { palette.accent } else { palette.muted })
                .bg(bg);
            f.buffer_mut()
                .set_stringn(body.x, body.y, &label, usize::from(title_limit), style);
        }
    }
    let after_header = Rect::new(
        body.x,
        body.y + header_height,
        body.width,
        body.height.saturating_sub(header_height),
    );
    if after_header.width == 0 || after_header.height == 0 {
        return;
    }
    let unavailable_message = match &doc.document().availability {
        NoteAvailability::InvalidUtf8 => Some(
            "Note file is not valid UTF-8.\nThe original file was preserved.\nPress Ctrl+S to retry loading or save as a new note."
                .to_owned(),
        ),
        NoteAvailability::Unreadable(error) => Some(format!(
            "Note file is unreadable.\n{error}\nThe original file was preserved.\nPress Ctrl+S to retry loading or save as a new note."
        )),
        _ => None,
    };
    if let Some(message) = unavailable_message {
        f.render_widget(
            Paragraph::new(message)
                .style(Style::new().fg(palette.muted).bg(bg))
                .wrap(Wrap { trim: false }),
            after_header,
        );
        return;
    }
    let search_open = doc.search_open();
    let bar_height = u16::from(search_open && after_header.height >= 2);
    let editor = Rect::new(
        after_header.x,
        after_header.y,
        after_header.width,
        after_header.height.saturating_sub(bar_height),
    );
    let search_bar_rect = (bar_height > 0).then(|| {
        Rect::new(
            after_header.x,
            after_header.bottom() - 1,
            after_header.width,
            1,
        )
    });
    if editor.width == 0 || editor.height == 0 {
        return;
    }
    doc.ensure_search_matches();
    let digits = doc.logical_line_count().max(1).to_string().len();
    let editor_width = usize::from(editor.width);
    let raw_gutter = if show_line_numbers { digits + 2 } else { 0 };
    let gutter_width = raw_gutter.min(editor_width.saturating_sub(1));
    let remaining = editor_width.saturating_sub(gutter_width);
    let scrollbar_width = usize::from(remaining > 1);
    let content_width = remaining.saturating_sub(scrollbar_width).max(1);
    let content_height = usize::from(editor.height);
    let content = Rect::new(
        editor.x + gutter_width as u16,
        editor.y,
        content_width as u16,
        editor.height,
    );
    doc.ensure_layout_for_draw(content_width);
    doc.clamp_scroll_for_width(content_width, content_height);
    doc.apply_pending_search_reveal(content_width, content_height);
    let scroll = doc.scroll();
    let cursor = doc.cursor();
    let selection = doc.selected_range();
    let text = doc.text();
    let lines = doc.layout_lines();
    let numbers = doc.layout_logical_line_numbers();
    let search = doc.search();
    let cursor_line = cursor_row(lines, cursor);
    let cursor_column = cursor_visual_col(text, lines, cursor);
    hits.notepad_areas.push((pane, content));
    let base_style = Style::new().fg(Color::Rgb(220, 223, 234)).bg(bg);
    let gutter_style = Style::new().fg(palette.muted).bg(bg);
    let selection_style = Style::new().fg(bg).bg(palette.accent);
    let cursor_style = Style::new()
        .fg(bg)
        .bg(palette.accent)
        .add_modifier(Modifier::BOLD);
    let (search_current_style, search_secondary_style) = search_highlight_styles(&palette);
    let search_active = search.open && search.submitted && !search.matches.is_empty();
    let search_selected = if search.matches.is_empty() {
        0
    } else {
        search.selected.min(search.matches.len() - 1)
    };
    for row in 0..content_height {
        let line_index = scroll + row;
        if line_index >= lines.len() {
            break;
        }
        let y = editor.y + row as u16;
        if gutter_width > 0 {
            let number = numbers.get(line_index).copied().flatten();
            let label = match number {
                Some(number) => format!(" {:>digits$} ", number),
                None => " ".repeat(gutter_width),
            };
            f.buffer_mut()
                .set_stringn(editor.x, y, &label, gutter_width, gutter_style);
        }
        let line = lines[line_index];
        let slice = &text[line.start..line.end];
        let mut x = content.x;
        let mut column = 0usize;
        if line_index == cursor_line && line.start == line.end && x < content.right() {
            let cell = &mut f.buffer_mut()[(x, y)];
            cell.set_symbol(" ");
            cell.set_style(cursor_style);
        }
        for (offset, grapheme) in UnicodeSegmentation::grapheme_indices(slice, true) {
            if x >= content.right() {
                break;
            }
            let absolute = line.start + offset;
            let glyph_width = if grapheme == "\t" {
                4 - column % 4
            } else {
                UnicodeWidthStr::width(grapheme)
            };
            let is_selected =
                selection.is_some_and(|(start, end)| absolute >= start && absolute < end);
            let is_cursor = absolute == cursor;
            let mut search_current = false;
            let mut search_secondary = false;
            if search_active {
                let grapheme_end = absolute + grapheme.len();
                let match_start = search.matches.partition_point(|&(_, end)| end <= absolute);
                for (match_index, &(start, end)) in
                    search.matches.iter().enumerate().skip(match_start)
                {
                    if start >= grapheme_end {
                        break;
                    }
                    if end <= absolute {
                        continue;
                    }
                    if match_index == search_selected {
                        search_current = true;
                        break;
                    }
                    search_secondary = true;
                }
            }
            let style = if is_cursor {
                cursor_style
            } else if search_current {
                search_current_style
            } else if is_selected {
                selection_style
            } else if search_secondary {
                search_secondary_style
            } else {
                base_style
            };
            if grapheme == "\t" {
                for offset in 0..glyph_width.max(1) {
                    let xx = x.saturating_add(offset as u16);
                    if xx >= content.right() {
                        break;
                    }
                    let cell = &mut f.buffer_mut()[(xx, y)];
                    cell.set_symbol(" ");
                    cell.set_style(style);
                }
                x = x.saturating_add(glyph_width.max(1) as u16);
                column += glyph_width;
            } else if glyph_width == 0 {
                continue;
            } else {
                let max_width = usize::from(content.right().saturating_sub(x));
                f.buffer_mut().set_stringn(x, y, grapheme, max_width, style);
                x = x.saturating_add(glyph_width as u16);
                column += glyph_width;
            }
        }
        if line_index == cursor_line {
            let cursor_x = content
                .x
                .saturating_add((cursor_column as u16).min(content.width.saturating_sub(1)));
            if cursor_x >= content.x && cursor_x < content.right() {
                let cell = &mut f.buffer_mut()[(cursor_x, y)];
                cell.set_style(cursor_style);
            }
        }
    }
    let max_scroll = lines.len().saturating_sub(content_height);
    if max_scroll > 0 && scrollbar_width == 1 && editor.height > 0 {
        let track = Rect::new(editor.right() - 1, editor.y, 1, editor.height);
        let max_scroll_u16 = max_scroll.min(usize::from(u16::MAX)) as u16;
        let scroll_u16 = scroll.min(max_scroll).min(usize::from(u16::MAX)) as u16;
        let thumb = draw_scrollbar(f, track, max_scroll_u16, scroll_u16, palette, bg);
        hits.notepad_scrollbars.push(Scrollbar {
            pane,
            track,
            thumb,
            max_scroll: max_scroll_u16,
        });
    }
    if let Some(bar_rect) = search_bar_rect {
        let match_count = if search.submitted {
            search.matches.len()
        } else {
            0
        };
        if let Some(bar) = draw_search_bar(
            f,
            bar_rect,
            &palette,
            SearchBarModel {
                pane,
                query: &search.input,
                focused: search.focused,
                stale: false,
                submitted: search.submitted,
                match_count,
                selected: search.selected,
            },
        ) {
            hits.notepad_search_bars.push(bar);
        }
    }
}

fn draw_answer(f: &mut Frame, app: &mut App, pane: crate::bsp::PaneId, body: Rect, bg: Color) {
    let lines = if app.recorded_answer_view(pane).is_some() {
        app.recorded_answer(pane)
            .map(|answer| crate::answer::render(&answer))
            .unwrap_or_else(|| vec![Line::raw("No recorded answer for this turn.")])
    } else if let Some(event) = app.answer_event().filter(|event| event.question.is_some()) {
        let question = event.question.as_ref().unwrap();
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
        lines
    } else {
        app.answer_viewport(pane);
        f.render_widget(
            Paragraph::new("Waiting for a question.")
                .style(Style::new().fg(app.theme.palette().muted).bg(bg))
                .wrap(Wrap { trim: false }),
            body,
        );
        return;
    };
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

fn draw_detail_settings_popup(
    frame: &mut Frame,
    app: &mut App,
    palette: &Palette,
    hits: &mut HitRects,
) {
    use crate::detail_settings::{DetailSettingAction, SectionState};
    let Some(menu) = app.detail_settings_menu.clone() else {
        return;
    };
    let screen = frame.area();
    if screen.width < 20 || screen.height < 6 {
        return;
    }
    let two_columns = screen.width >= 80;
    let width = if two_columns {
        screen.width.saturating_sub(2).min(104)
    } else {
        screen.width.saturating_sub(2).min(58)
    };
    let anchor = hits
        .detail_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == menu.pane)
        .map(|(_, rect)| *rect);
    let all = &DetailSettingAction::ALL;
    let left_entries: Vec<(Option<DetailSettingAction>, &'static str)> = {
        let mut entries = vec![(None, "Summary")];
        for action in all[0..4].iter() {
            entries.push((Some(*action), action.label()));
        }
        entries.push((None, "Presentation"));
        entries.push((Some(all[4]), all[4].label()));
        entries.push((None, "Sections"));
        for action in all[5..20].iter() {
            entries.push((Some(*action), action.label()));
        }
        entries.push((None, "Actions"));
        for action in all[20..23].iter() {
            entries.push((Some(*action), action.label()));
        }
        entries
    };
    let right_entries: Vec<(Option<DetailSettingAction>, &'static str)> = {
        let mut entries = vec![(None, "Instructions")];
        for action in all[23..28].iter() {
            entries.push((Some(*action), action.label()));
        }
        entries.push((None, "Execution operations"));
        for action in all[28..39].iter() {
            entries.push((Some(*action), action.label()));
        }
        entries.push((None, "Command execution"));
        for action in all[39..45].iter() {
            entries.push((Some(*action), action.label()));
        }
        entries
    };

    let max_entries = left_entries.len().max(right_entries.len()) as u16;
    let height = if two_columns {
        screen.height.saturating_sub(2).min(max_entries + 2)
    } else {
        screen.height.saturating_sub(2).min(18)
    };
    let x = anchor
        .map(|button| button.x.saturating_sub(width.saturating_sub(4)))
        .unwrap_or_else(|| screen.x + (screen.width - width) / 2)
        .max(screen.x)
        .min(screen.right().saturating_sub(width));
    let y = anchor
        .map(|button| button.y + 1)
        .unwrap_or(screen.y + 1)
        .min(screen.bottom().saturating_sub(height))
        .max(screen.y);
    let popup = Rect::new(x, y, width, height);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Block::bordered()
            .title(" Detail settings ")
            .style(Style::new().fg(Color::White).bg(palette.surface)),
        popup,
    );
    hits.detail_settings_popup = Some(popup);
    let inner = Rect::new(
        popup.x + 1,
        popup.y + 1,
        popup.width.saturating_sub(2),
        popup.height.saturating_sub(2),
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let selected = menu
        .selected
        .min(DetailSettingAction::ALL.len().saturating_sub(1));
    let selected_action = DetailSettingAction::ALL[selected];

    let setting_row = |app: &App,
                       action: Option<DetailSettingAction>,
                       label: &str,
                       col_width: usize|
     -> (Line<'static>, Vec<(usize, usize, DetailSettingAction)>) {
        match action {
            None => (
                Line::styled(
                    format!(" {label}"),
                    Style::new().fg(palette.accent).add_modifier(Modifier::BOLD),
                ),
                Vec::new(),
            ),
            Some(DetailSettingAction::Section(kind)) => {
                let current = app.detail_settings.state(kind);
                let mut states_text = String::new();
                let mut option_offsets = Vec::new();
                let prefix = format!("   {label}");
                let options: Vec<(String, SectionState)> = SectionState::ALL
                    .into_iter()
                    .map(|state| {
                        let text = if state == current {
                            format!("[{}]", state.label())
                        } else {
                            state.label().to_owned()
                        };
                        (text, state)
                    })
                    .collect();
                for (index, (text, state)) in options.iter().enumerate() {
                    if index > 0 {
                        states_text.push(' ');
                    }
                    option_offsets.push((
                        UnicodeWidthStr::width(states_text.as_str()),
                        UnicodeWidthStr::width(text.as_str()),
                        state,
                    ));
                    states_text.push_str(text);
                }
                let pad = col_width
                    .saturating_sub(
                        UnicodeWidthStr::width(prefix.as_str())
                            + UnicodeWidthStr::width(states_text.as_str()),
                    )
                    .max(1);
                let base = UnicodeWidthStr::width(prefix.as_str()) + pad;
                let text = trunc(
                    &format!("{prefix}{}{states_text}", " ".repeat(pad)),
                    col_width,
                );
                let options = option_offsets
                    .into_iter()
                    .filter_map(|(offset, length, state)| {
                        (base + offset + length <= col_width).then_some((
                            base + offset,
                            length,
                            DetailSettingAction::SetSection(kind, *state),
                        ))
                    })
                    .collect();
                (Line::from(text), options)
            }
            Some(action) => {
                let value = app.detail_settings.action_value(action);
                let text = if value.is_empty() {
                    format!("   {label}")
                } else {
                    let prefix = format!("   {label}");
                    let pad = col_width.saturating_sub(
                        UnicodeWidthStr::width(prefix.as_str())
                            + UnicodeWidthStr::width(value.as_str()),
                    );
                    format!("{prefix}{}{value}", " ".repeat(pad.max(1)))
                };
                (Line::from(trunc(&text, col_width)), Vec::new())
            }
        }
    };
    if two_columns {
        let gap = 2u16;
        let col_width = usize::from(inner.width.saturating_sub(gap) / 2);
        let left_rect = Rect::new(inner.x, inner.y, col_width as u16, inner.height);
        let right_rect = Rect::new(
            inner.x + col_width as u16 + gap,
            inner.y,
            inner.width.saturating_sub(col_width as u16 + gap),
            inner.height,
        );
        let visible = inner.height as usize;
        let left_selected = left_entries
            .iter()
            .position(|(action, _)| *action == Some(selected_action));
        let right_selected = right_entries
            .iter()
            .position(|(action, _)| *action == Some(selected_action));
        let left_first =
            left_selected.map_or(0, |row| row.saturating_sub(visible.saturating_sub(1)));
        let right_first =
            right_selected.map_or(0, |row| row.saturating_sub(visible.saturating_sub(1)));
        let mut left_lines = Vec::new();
        for (row, (action, label)) in left_entries
            .iter()
            .enumerate()
            .skip(left_first)
            .take(visible)
        {
            let screen_row = row - left_first;
            let (line, options) = setting_row(app, *action, label, col_width);
            for (offset, length, option_action) in options {
                hits.detail_settings_rows.push((
                    Rect::new(
                        left_rect.x.saturating_add(offset as u16),
                        left_rect.y + screen_row as u16,
                        length as u16,
                        1,
                    ),
                    option_action,
                ));
            }
            if let Some(action) = action {
                let rect = Rect::new(
                    left_rect.x,
                    left_rect.y + screen_row as u16,
                    left_rect.width,
                    1,
                );
                hits.detail_settings_rows.push((rect, *action));
                if *action == selected_action {
                    left_lines.push(styled_selected_line(line, palette));
                    continue;
                }
            }
            left_lines.push(line);
        }
        frame.render_widget(Paragraph::new(left_lines), left_rect);
        let right_width = usize::from(right_rect.width);
        let mut right_lines = Vec::new();
        for (row, (action, label)) in right_entries
            .iter()
            .enumerate()
            .skip(right_first)
            .take(visible)
        {
            let screen_row = row - right_first;
            let (line, options) = setting_row(app, *action, label, right_width);
            for (offset, length, option_action) in options {
                hits.detail_settings_rows.push((
                    Rect::new(
                        right_rect.x.saturating_add(offset as u16),
                        right_rect.y + screen_row as u16,
                        length as u16,
                        1,
                    ),
                    option_action,
                ));
            }
            if let Some(action) = action {
                let rect = Rect::new(
                    right_rect.x,
                    right_rect.y + screen_row as u16,
                    right_rect.width,
                    1,
                );
                hits.detail_settings_rows.push((rect, *action));
                if *action == selected_action {
                    right_lines.push(styled_selected_line(line, palette));
                    continue;
                }
            }
            right_lines.push(line);
        }
        if right_lines.len() < visible {
            let hint = " Enter/Space change · ←/→ state · Esc close";
            right_lines.push(Line::styled(
                trunc(hint, right_width),
                Style::new().fg(palette.muted),
            ));
        }
        frame.render_widget(Paragraph::new(right_lines), right_rect);
    } else {
        let mut entries: Vec<(Option<DetailSettingAction>, &'static str)> = Vec::new();
        entries.extend(left_entries);
        entries.extend(right_entries);
        let selected_row = entries
            .iter()
            .position(|(action, _)| *action == Some(selected_action))
            .unwrap_or(0);
        let visible = inner.height as usize;
        let first = selected_row.saturating_sub(visible.saturating_sub(1));
        let col_width = usize::from(inner.width);
        let mut lines = Vec::new();
        for (row, (action, label)) in entries.iter().enumerate().skip(first).take(visible) {
            let screen_row = row - first;
            let (line, options) = setting_row(app, *action, label, col_width);
            for (offset, length, option_action) in options {
                hits.detail_settings_rows.push((
                    Rect::new(
                        inner.x.saturating_add(offset as u16),
                        inner.y + screen_row as u16,
                        length as u16,
                        1,
                    ),
                    option_action,
                ));
            }
            if let Some(action) = action {
                let rect = Rect::new(inner.x, inner.y + screen_row as u16, inner.width, 1);
                hits.detail_settings_rows.push((rect, *action));
                if *action == selected_action {
                    lines.push(styled_selected_line(line, palette));
                    continue;
                }
            }
            lines.push(line);
        }
        frame.render_widget(Paragraph::new(lines), inner);
    }
}

fn draw_notepad_settings_popup(
    frame: &mut Frame,
    app: &App,
    palette: &Palette,
    hits: &mut HitRects,
) {
    use crate::notepad_settings::NotepadSettingAction;
    let Some(menu) = app.notepad_settings_menu.as_ref() else {
        return;
    };
    let screen = frame.area();
    if screen.width < 18 || screen.height < 5 {
        return;
    }
    let width = screen.width.saturating_sub(2).min(34);
    let height = 5u16.min(screen.height);
    let anchor = hits
        .notepad_settings_buttons
        .iter()
        .find(|(pane, _)| *pane == menu.pane)
        .map(|(_, rect)| *rect);
    let x = anchor
        .map(|button| button.x.saturating_sub(width.saturating_sub(4)))
        .unwrap_or_else(|| screen.x + (screen.width - width) / 2)
        .max(screen.x)
        .min(screen.right().saturating_sub(width));
    let y = anchor
        .map(|button| button.y + 1)
        .unwrap_or(screen.y + 1)
        .min(screen.bottom().saturating_sub(height))
        .max(screen.y);
    let popup = Rect::new(x, y, width, height);
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Block::bordered()
            .title(" Notepad settings ")
            .style(Style::new().fg(Color::White).bg(palette.surface)),
        popup,
    );
    hits.notepad_settings_popup = Some(popup);
    let inner = Rect::new(
        popup.x + 1,
        popup.y + 1,
        popup.width.saturating_sub(2),
        popup.height.saturating_sub(2),
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let col_width = usize::from(inner.width);
    let selected = menu
        .selected
        .min(NotepadSettingAction::ALL.len().saturating_sub(1));
    let mut lines = Vec::new();
    for (index, action) in NotepadSettingAction::ALL.into_iter().enumerate() {
        let value = app.notepad_settings.action_value(action);
        let label = action.label();
        let prefix = format!("   {label}");
        let pad = col_width.saturating_sub(
            UnicodeWidthStr::width(prefix.as_str()) + UnicodeWidthStr::width(value.as_str()),
        );
        let line = Line::from(trunc(
            &format!("{prefix}{}{value}", " ".repeat(pad.max(1))),
            col_width,
        ));
        let line = if index == selected {
            styled_selected_line(line, palette)
        } else {
            line
        };
        lines.push(line);
        if index == selected {
            hits.notepad_settings_rows.push((
                Rect::new(inner.x, inner.y + index as u16, inner.width, 1),
                action,
            ));
        }
    }
    if lines.len() < usize::from(inner.height) {
        lines.push(Line::styled(
            trunc(" Enter/Space toggle · Esc close", col_width),
            Style::new().fg(palette.muted),
        ));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn styled_selected_line(line: Line<'static>, palette: &Palette) -> Line<'static> {
    line.style(Style::new().fg(palette.background).bg(palette.accent))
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
    if app.search_bar_pane() != Some(pane) || body.height < 2 {
        draw_detail_content(f, app, pane, body, bg, hits);
        return;
    }
    let content = Rect::new(body.x, body.y, body.width, body.height - 1);
    let bar = Rect::new(body.x, content.bottom(), body.width, 1);
    draw_detail_content(f, app, pane, content, bg, hits);
    let palette = app.theme.palette();
    draw_inline_search_bar(f, app, pane, bar, &palette, hits);
}

struct SearchBarModel<'a> {
    pane: crate::bsp::PaneId,
    query: &'a PromptInput,
    focused: bool,
    stale: bool,
    submitted: bool,
    match_count: usize,
    selected: usize,
}

fn draw_inline_search_bar(
    f: &mut Frame,
    app: &App,
    pane: crate::bsp::PaneId,
    rect: Rect,
    palette: &Palette,
    hits: &mut HitRects,
) {
    let Some(search) = app.session_search.as_ref() else {
        return;
    };
    if let Some(bar) = draw_search_bar(
        f,
        rect,
        palette,
        SearchBarModel {
            pane,
            query: &search.input,
            focused: search.focused,
            stale: search.stale,
            submitted: search.submitted.is_some(),
            match_count: search.results.len(),
            selected: search.selected,
        },
    ) {
        hits.search_bar = Some(bar);
    }
}

fn draw_search_bar(
    f: &mut Frame,
    rect: Rect,
    palette: &Palette,
    model: SearchBarModel<'_>,
) -> Option<crate::app::SearchBarHits> {
    if rect.width == 0 || rect.height == 0 {
        return None;
    }
    let base = Style::new().fg(Color::White).bg(palette.surface);
    f.render_widget(
        Paragraph::new(" ".repeat(rect.width as usize)).style(base),
        rect,
    );
    let y = rect.y;
    let mut right = rect.right();
    let mut take = |width: u16| -> Rect {
        if right.saturating_sub(width) >= rect.x {
            let slot = Rect::new(right - width, y, width, 1);
            right -= width;
            slot
        } else {
            Rect::new(rect.x, y, 0, 1)
        }
    };
    let close = take(3);
    let next = take(3);
    let prev = take(3);
    let controls_right = right;
    let query_text: String = model.query.text.iter().collect();
    let status = if model.stale {
        "Stale · Enter to re-search".to_owned()
    } else if model.submitted {
        if model.match_count == 0 {
            "0 matches".to_owned()
        } else {
            format!(
                "{}/{}",
                model.selected.min(model.match_count - 1) + 1,
                model.match_count
            )
        }
    } else if query_text.trim().is_empty() {
        String::new()
    } else {
        "Enter to search".to_owned()
    };
    let status_width = if status.is_empty() {
        0
    } else {
        (UnicodeWidthStr::width(status.as_str()) as u16 + 2)
            .min(controls_right.saturating_sub(rect.x + 8))
    };
    let status_rect = Rect::new(controls_right - status_width, y, status_width, 1);
    let query_rect = Rect::new(rect.x, y, status_rect.x.saturating_sub(rect.x), 1);
    let field = Rect::new(
        query_rect.x + 1,
        query_rect.y,
        query_rect.width.saturating_sub(2),
        1,
    );
    let focused = model.focused;
    let query_style = if focused {
        Style::new().fg(Color::White).bg(palette.surface)
    } else {
        Style::new()
            .fg(Color::Rgb(200, 205, 220))
            .bg(palette.surface)
    };
    if !query_text.is_empty() || focused {
        let caret = model.query.cursor.min(model.query.text.len());
        let field_width = usize::from(field.width);
        let mut offset = 0usize;
        let before = model.query.text[..caret]
            .iter()
            .rev()
            .take_while(|c| {
                let next = offset + c.width().unwrap_or(0);
                if field_width > 0 && next > field_width {
                    return false;
                }
                offset = next;
                true
            })
            .count();
        let visible: String = model.query.text[caret - before..].iter().collect();
        f.render_widget(Paragraph::new(visible).style(query_style), field);
        if focused && field.width > 0 {
            let cursor_x = field.x + (offset as u16).min(field.width.saturating_sub(1));
            f.set_cursor_position((cursor_x, field.y));
        }
    } else if field.width > 0 {
        f.render_widget(
            Paragraph::new("Type to search")
                .style(Style::new().fg(palette.muted).bg(palette.surface)),
            field,
        );
    }
    if status_width > 0 && !status.is_empty() {
        f.render_widget(
            Paragraph::new(format!(" {status}")).style(
                Style::new()
                    .fg(if model.stale {
                        palette.accent
                    } else {
                        palette.muted
                    })
                    .bg(palette.surface),
            ),
            status_rect,
        );
    }
    for (button, label, active) in [
        (prev, " ↑ ", model.submitted && model.match_count > 0),
        (next, " ↓ ", model.submitted && model.match_count > 0),
        (close, " ✕ ", true),
    ] {
        if button.width > 0 {
            f.render_widget(
                Paragraph::new(label).style(
                    Style::new()
                        .fg(if active {
                            palette.accent
                        } else {
                            palette.muted
                        })
                        .bg(palette.surface),
                ),
                button,
            );
        }
    }
    Some(crate::app::SearchBarHits {
        pane: model.pane,
        rect,
        query: query_rect,
        prev,
        next,
        close,
    })
}

enum DetailPlaceholder {
    Blank,
    ExecutionUnavailable,
    TurnUnavailable,
}

struct DetailBuild {
    lines: Vec<Line<'static>>,
    maps: Vec<crate::execution::LineMap>,
    sections: Vec<crate::execution::DetailSection>,
    pending: bool,
    header_lines: Vec<crate::session::document::SummaryHeaderLine>,
}

fn draw_detail_content(
    f: &mut Frame,
    app: &mut App,
    pane: crate::bsp::PaneId,
    body: Rect,
    bg: Color,
    hits: &mut HitRects,
) {
    let in_context = app.detail_mode().is_context();
    let pinned = app.prepare_detail(pane).pinned.is_some();
    let detail_tab = app
        .detail_tab_id(pane)
        .expect("prepared Detail pane has a Detail tab");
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
    let pin_label = "\u{f08d}";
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
    let settings_label = "\u{f1de}";
    let settings_width = settings_label.width() as u16;
    const HEADER_BUTTON_GAP: u16 = 2;
    if settings_width > 0
        && body.width > pin_width + HEADER_BUTTON_GAP + settings_width
        && button.x >= body.x + HEADER_BUTTON_GAP + settings_width
    {
        let settings_button = Rect::new(
            button.x.saturating_sub(HEADER_BUTTON_GAP + settings_width),
            body.y,
            settings_width,
            1,
        );
        let open = app
            .detail_settings_menu
            .as_ref()
            .is_some_and(|menu| menu.pane == pane);
        let style = if open {
            key_style(&palette)
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            key_style(&palette)
        };
        hits.detail_settings_buttons.push((pane, settings_button));
        f.render_widget(
            Paragraph::new(Span::styled(settings_label, style)),
            settings_button,
        );
        actions_end = settings_button.x;
    }
    if has_snapshot && body.width >= pin_width + 5 {
        let width = if body.width >= 34 { 6 } else { 4 };
        let live = Rect::new(actions_end.saturating_sub(width + 1), body.y, width, 1);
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
    if app.detail_flow_active(pane)
        && !app
            .detail_view(pane)
            .is_some_and(|view| view.viewport.metadata)
        && app.prepare_flow_draw(pane, body.width, body.height, &palette)
    {
        if let Some(view) = app.win.details.get_mut(&detail_tab) {
            if view.cache.has_document() {
                view.cache.clear();
            }
        }
        draw_flow_detail(f, app, pane, body, bg, &palette, hits);
        return;
    }
    let Some(index) = event_index else {
        if let Some(view) = app.win.details.get_mut(&detail_tab) {
            view.cache.clear();
        }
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
    let detail_target = app.detail_id(pane);
    let supplementary_target = detail_target
        .as_ref()
        .is_some_and(|target| matches!(target.id, crate::app::DetailId::Supplementary));
    let turn_target = detail_target.as_ref().and_then(|target| match &target.id {
        crate::app::DetailId::Turn(id) => Some(id.clone()),
        _ => None,
    });
    let execution_target = detail_target.as_ref().and_then(|target| match &target.id {
        crate::app::DetailId::Execution(id) => Some(id.clone()),
        _ => None,
    });
    let target_activity = detail_target.and_then(|target| match target.id {
        crate::app::DetailId::Imported(id) => Some(id),
        _ => None,
    });
    let imported = if supplementary_target || turn_target.is_some() || execution_target.is_some() {
        None
    } else {
        detail_record.and_then(|record| {
            let s = record.snapshot()?;
            let view = match input {
                Some(i) => s.semantic_input(i.model, i.item),
                None => {
                    let id = target_activity
                        .as_deref()
                        .filter(|id| s.resolve(id).is_some())
                        .or_else(|| record.projection().wall_ids.get(index).map(String::as_str))?;
                    s.semantic_activity(id)?
                }
            };
            Some((s, view))
        })
    };
    let has_imported = imported.is_some();
    let playback_deadline = detail_record
        .and_then(|record| record.playback())
        .and_then(|player| player.frame_deadline());
    let demo_clock = detail_record.map_or(0, |record| record.demo_clock());
    let demo_io = detail_record
        .and_then(|record| record.events().get(index))
        .map_or("", |event| event.io.label());
    let (id, title, st, tokens, timing, file) = if supplementary_target {
        (
            0,
            "Supplementary evidence".to_owned(),
            Status::Unknown,
            None,
            String::new(),
            None,
        )
    } else if turn_target.is_some() {
        (
            0,
            "Turn".to_owned(),
            Status::Unknown,
            None,
            String::new(),
            None,
        )
    } else if execution_target.is_some() {
        (
            0,
            "Execution".to_owned(),
            Status::Unknown,
            None,
            String::new(),
            None,
        )
    } else if let Some((s, view)) = &imported {
        use crate::execution;
        let round = (!in_context)
            .then(|| {
                target_activity
                    .as_deref()
                    .and_then(|id| s.access().round(id))
            })
            .flatten();
        if let Some(round) = round {
            (
                index as u64 + 1,
                format!(
                    "Round {:02} · {}",
                    round.number(),
                    crate::session::document::presentation_label(s, view)
                ),
                Status::from(round.model().status()),
                round
                    .usage()
                    .map(|tokens| {
                        tokens
                            .total
                            .or_else(|| {
                                tokens
                                    .input
                                    .zip(tokens.output)
                                    .map(|(input, output)| input + output)
                            })
                            .or(tokens.input)
                            .unwrap_or(0)
                    })
                    .filter(|total| *total > 0),
                String::new(),
                crate::execution::round_file(s, round),
            )
        } else {
            let display = detail_record
                .and_then(|record| record.projection().wall.action(view.id))
                .and_then(|action| s.semantic_activity(&action.command));
            let display = display.as_ref().unwrap_or(view);
            (
                index as u64 + 1,
                execution::title_for(s, display),
                Status::from(display.status),
                None,
                execution::timing(display, in_context),
                execution::target(&display.content),
            )
        }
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
    let expanded = app
        .detail_view(pane)
        .is_some_and(|view| view.viewport.metadata);
    // Live mode temporarily unfolds the current section (Fold/Hide
    // included); turning live off restores configured presentation.
    let auto_reveal_current = if app.detail_view(pane).is_some_and(|view| view.live) {
        match detail_record.and_then(|record| record.playback()) {
            Some(player) => crate::execution::AutoReveal::Frontier(player.delivered_records()),
            None => crate::execution::AutoReveal::Current,
        }
    } else {
        crate::execution::AutoReveal::Off
    };
    let is_round_target = imported.as_ref().is_some_and(|(s, _)| {
        !in_context
            && target_activity
                .as_deref()
                .and_then(|id| s.access().round(id))
                .is_some()
    });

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
    let mut timing = timing;
    let mut body_timing = None;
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

    let doc_width = body.width;
    let cache_key = app.detail_document_cache_key(
        pane,
        doc_width,
        in_context,
        index,
        app.detail_id(pane),
        palette,
    );
    let cache_key = cache_key.expect("resolved non-Flow Detail has a cache key");
    let mut deferred = None;
    let doc = if let Some(cached) = app
        .detail_view(pane)
        .and_then(|view| view.cache.document(&cache_key))
    {
        cached
    } else {
        let built: Result<DetailBuild, DetailPlaceholder> = (|| {
            let playback_for_detail = detail_record.and_then(|record| record.playback());
            if supplementary_target {
                let Some(s) = detail_record.and_then(|record| record.snapshot()) else {
                    return Err(DetailPlaceholder::Blank);
                };
                let (section_expansion, section_reveals, focused_section) = app
                    .detail_view(pane)
                    .map(|view| {
                        (
                            view.viewport.section_expansion().clone(),
                            view.viewport.section_reveals().clone(),
                            view.viewport.focused_section().map(str::to_owned),
                        )
                    })
                    .unwrap_or_default();
                let (mut lines, mut maps, mut sections, pending) = if expanded {
                    let lines = crate::execution::supplementary_metadata(s);
                    let maps = synthetic_maps(lines.len());
                    (lines, maps, Vec::new(), false)
                } else {
                    let rendered = crate::execution::supplementary_playback_detail_with_settings(
                        s,
                        &palette,
                        playback_for_detail,
                        app.win.reveal_rate,
                        &app.detail_settings,
                        (
                            &section_expansion,
                            &section_reveals,
                            focused_section.as_deref(),
                            auto_reveal_current,
                        ),
                    );
                    (
                        rendered.lines,
                        rendered.maps,
                        rendered.sections,
                        rendered.pending,
                    )
                };
                if !expanded && app.metadata_section_visible() {
                    append_metadata_section(&mut lines, &mut sections, app, pane, &palette, || {
                        crate::execution::supplementary_metadata(s)
                    });
                    pad_maps(&mut maps, lines.len());
                }
                return Ok(DetailBuild {
                    lines,
                    maps,
                    sections,
                    pending,
                    header_lines: Vec::new(),
                });
            }
            if let Some(execution_id) = execution_target.as_deref() {
                let Some(s) = detail_record.and_then(|record| record.snapshot()) else {
                    return Err(DetailPlaceholder::Blank);
                };
                let Some(execution) = s.access().execution(execution_id) else {
                    return Err(DetailPlaceholder::ExecutionUnavailable);
                };
                let (section_expansion, section_reveals, focused_section) = app
                    .detail_view(pane)
                    .map(|view| {
                        (
                            view.viewport.section_expansion().clone(),
                            view.viewport.section_reveals().clone(),
                            view.viewport.focused_section().map(str::to_owned),
                        )
                    })
                    .unwrap_or_default();
                let (mut lines, mut maps, mut sections, pending) = if expanded {
                    let lines = crate::execution::execution_metadata(s, execution);
                    let maps = synthetic_maps(lines.len());
                    (lines, maps, Vec::new(), false)
                } else {
                    let rendered = crate::execution::execution_playback_detail_with_settings(
                        s,
                        execution,
                        &palette,
                        playback_for_detail,
                        app.win.reveal_rate,
                        &app.detail_settings,
                        (
                            &section_expansion,
                            &section_reveals,
                            focused_section.as_deref(),
                            auto_reveal_current,
                        ),
                    );
                    (
                        rendered.lines,
                        rendered.maps,
                        rendered.sections,
                        rendered.pending,
                    )
                };
                if !expanded && app.metadata_section_visible() {
                    append_metadata_section(&mut lines, &mut sections, app, pane, &palette, || {
                        crate::execution::execution_metadata(s, execution)
                    });
                    pad_maps(&mut maps, lines.len());
                }
                return Ok(DetailBuild {
                    lines,
                    maps,
                    sections,
                    pending,
                    header_lines: Vec::new(),
                });
            }
            if let Some(turn_id) = turn_target.as_deref() {
                let Some(s) = detail_record.and_then(|record| record.snapshot()) else {
                    return Err(DetailPlaceholder::Blank);
                };
                let Some(turn) = s.access().turn(turn_id) else {
                    return Err(DetailPlaceholder::TurnUnavailable);
                };
                let (section_expansion, section_reveals, focused_section) = app
                    .detail_view(pane)
                    .map(|view| {
                        (
                            view.viewport.section_expansion().clone(),
                            view.viewport.section_reveals().clone(),
                            view.viewport.focused_section().map(str::to_owned),
                        )
                    })
                    .unwrap_or_default();
                let (mut lines, mut maps, mut sections, pending) = if expanded {
                    let lines = crate::execution::turn_metadata(s, turn);
                    let maps = synthetic_maps(lines.len());
                    (lines, maps, Vec::new(), false)
                } else {
                    let rendered = crate::execution::turn_playback_detail_with_settings(
                        s,
                        turn,
                        &palette,
                        playback_for_detail,
                        app.win.reveal_rate,
                        &app.detail_settings,
                        (
                            &section_expansion,
                            &section_reveals,
                            focused_section.as_deref(),
                            auto_reveal_current,
                        ),
                    );
                    (
                        rendered.lines,
                        rendered.maps,
                        rendered.sections,
                        rendered.pending,
                    )
                };
                if !expanded && app.metadata_section_visible() {
                    append_metadata_section(&mut lines, &mut sections, app, pane, &palette, || {
                        crate::execution::turn_metadata(s, turn)
                    });
                    pad_maps(&mut maps, lines.len());
                }
                return Ok(DetailBuild {
                    lines,
                    maps,
                    sections,
                    pending,
                    header_lines: Vec::new(),
                });
            }
            if let Some((s, view)) = imported.as_ref() {
                let mut pending = false;
                let mut progress_row = 0;
                let action =
                    detail_record.and_then(|record| record.projection().wall.action(view.id));
                let group = detail_record.and_then(|record| record.projection().group(view.id));
                let (section_expansion, section_reveals, focused_section) = app
                    .detail_view(pane)
                    .map(|view| {
                        (
                            view.viewport.section_expansion().clone(),
                            view.viewport.section_reveals().clone(),
                            view.viewport.focused_section().map(str::to_owned),
                        )
                    })
                    .unwrap_or_default();
                let mut detail_sections = Vec::new();
                let mut detail_doc_len = None;
                let round = (!in_context)
                    .then(|| {
                        target_activity
                            .as_deref()
                            .and_then(|id| s.access().round(id))
                    })
                    .flatten();
                let mut header_lines = Vec::new();
                let mut prepared_round = None;
                if is_round_target {
                    if let Some(round) = round.as_ref() {
                        if expanded {
                            header_lines = crate::session::document::round_summary_lines(
                                round,
                                &app.detail_settings,
                            );
                        } else {
                            let (header, rendered) = crate::execution::round_detail_with_header(
                                s,
                                *round,
                                &palette,
                                playback_for_detail,
                                app.win.reveal_rate,
                                &app.detail_settings,
                                (
                                    &section_expansion,
                                    &section_reveals,
                                    focused_section.as_deref(),
                                    auto_reveal_current,
                                ),
                            );
                            header_lines = header;
                            prepared_round = Some(rendered);
                        }
                    }
                }
                let (mut lines, mut maps) = if let Some(i) = input {
                    let lines = crate::execution::input_detail(
                        s,
                        i,
                        view,
                        &palette,
                        expanded,
                        playback_for_detail,
                    );
                    let maps = synthetic_maps(lines.len());
                    (lines, maps)
                } else if expanded {
                    let activity = s.resolve(view.id).unwrap();
                    let lines = if let Some(round) = round.as_ref() {
                        crate::execution::round_metadata(s, *round)
                    } else {
                        match (action, group) {
                            (Some(action), _) => {
                                crate::execution::action_metadata(s, activity, action)
                            }
                            (None, Some(group)) => {
                                crate::execution::grouped_metadata(s, activity, group)
                            }
                            (None, None) => crate::execution::metadata(s, activity),
                        }
                    };
                    let maps = synthetic_maps(lines.len());
                    (lines, maps)
                } else {
                    let (mut lines, mut maps, unfinished) = if let Some(round) = round.as_ref() {
                        let rendered = prepared_round.take().unwrap_or_else(|| {
                            crate::execution::round_detail_with_header(
                                s,
                                *round,
                                &palette,
                                playback_for_detail,
                                app.win.reveal_rate,
                                &app.detail_settings,
                                (
                                    &section_expansion,
                                    &section_reveals,
                                    focused_section.as_deref(),
                                    auto_reveal_current,
                                ),
                            )
                            .1
                        });
                        detail_sections = rendered.sections;
                        (rendered.lines, rendered.maps, rendered.pending)
                    } else {
                        match (action, group) {
                            (Some(action), _) => {
                                let rendered =
                                    crate::execution::action_playback_detail_with_settings(
                                        s,
                                        view,
                                        action,
                                        playback_for_detail,
                                        app.win.reveal_rate,
                                        &app.detail_settings,
                                        (
                                            &section_expansion,
                                            &section_reveals,
                                            focused_section.as_deref(),
                                            auto_reveal_current,
                                        ),
                                    );
                                detail_sections = rendered.sections;
                                (rendered.lines, rendered.maps, rendered.pending)
                            }
                            (None, Some(group)) => {
                                let rendered =
                                    crate::execution::grouped_playback_detail_with_settings(
                                        s,
                                        view,
                                        group,
                                        playback_for_detail,
                                        app.win.reveal_rate,
                                        &app.detail_settings,
                                        (
                                            &section_expansion,
                                            &section_reveals,
                                            focused_section.as_deref(),
                                            auto_reveal_current,
                                        ),
                                    );
                                detail_sections = rendered.sections;
                                (rendered.lines, rendered.maps, rendered.pending)
                            }
                            (None, None) => {
                                let rendered =
                                    crate::execution::content_playback_detail_with_settings(
                                        s,
                                        view,
                                        &palette,
                                        playback_for_detail,
                                        app.win.reveal_rate,
                                        &app.detail_settings,
                                        (
                                            &section_expansion,
                                            &section_reveals,
                                            focused_section.as_deref(),
                                            auto_reveal_current,
                                        ),
                                    );
                                detail_sections = rendered.sections;
                                (rendered.lines, rendered.maps, rendered.pending)
                            }
                        }
                    };
                    detail_doc_len = Some(lines.len());
                    pending = unfinished;
                    if in_context {
                        if let Some(round) = s.resolve(view.id).and_then(|a| a.round.as_ref()) {
                            let n = detail_record
                                .and_then(|record| record.projection().wall_groups.get(index))
                                .copied()
                                .unwrap_or(0)
                                + 1;
                            let summary: Vec<Line> = std::iter::once(format!(
                                "Round {n:02} · {} inputs",
                                round.inputs.len()
                            ))
                            .chain(
                                round
                                    .gaps
                                    .iter()
                                    .map(|g| format!("Coverage · {}", crate::execution::clean(g))),
                            )
                            .map(|t| crate::execution::styled_metric_line(&t))
                            .collect();
                            let count = summary.len();
                            lines.splice(0..0, summary);
                            let mut padding = synthetic_maps(count);
                            maps.splice(0..0, padding.drain(..));
                        }
                    }
                    if let Some(metrics) = body_timing.as_ref() {
                        lines.insert(0, crate::execution::styled_metric_line(metrics));
                        maps.insert(0, crate::execution::LineMap::synthetic());
                    }
                    if !in_context && round.is_none() {
                        let rows = crate::execution::execution_timing(view);
                        progress_row = rows.len();
                        let timing: Vec<Line> = rows
                            .into_iter()
                            .map(|line| crate::execution::styled_metric_line(&line))
                            .collect();
                        let count = timing.len();
                        lines.splice(0..0, timing);
                        let mut padding = synthetic_maps(count);
                        maps.splice(0..0, padding.drain(..));
                    }
                    (lines, maps)
                };
                if in_context {
                    let wall_count =
                        detail_record.map_or(0, |record| record.projection().wall_ids.len());
                    let progress =
                        if let Some(live) = detail_record.and_then(|record| record.live()) {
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
                                doc_width.saturating_sub(1),
                            )
                        };
                    let progress: Vec<Line> = progress
                        .into_iter()
                        .map(|line| Line::styled(line, DetailPalette::dim()))
                        .collect();
                    let count = progress.len();
                    lines.splice(progress_row..progress_row, progress);
                    let mut padding = synthetic_maps(count);
                    maps.splice(
                        progress_row..progress_row.min(maps.len()),
                        padding.drain(..),
                    );
                }
                if let Some(doc_len) = detail_doc_len {
                    let prefix = lines.len().saturating_sub(doc_len);
                    for section in &mut detail_sections {
                        section.line += prefix;
                    }
                }
                if !expanded && app.metadata_section_visible() {
                    append_metadata_section(
                        &mut lines,
                        &mut detail_sections,
                        app,
                        pane,
                        &palette,
                        || {
                            if let Some(i) = input {
                                crate::execution::input_detail(
                                    s,
                                    i,
                                    view,
                                    &palette,
                                    true,
                                    playback_for_detail,
                                )
                            } else {
                                let activity = s.resolve(view.id).unwrap();
                                if let Some(round) = round.as_ref() {
                                    crate::execution::round_metadata(s, *round)
                                } else {
                                    match (action, group) {
                                        (Some(action), _) => {
                                            crate::execution::action_metadata(s, activity, action)
                                        }
                                        (None, Some(group)) => {
                                            crate::execution::grouped_metadata(s, activity, group)
                                        }
                                        (None, None) => crate::execution::metadata(s, activity),
                                    }
                                }
                            }
                        },
                    );
                    pad_maps(&mut maps, lines.len());
                }
                return Ok(DetailBuild {
                    lines,
                    maps,
                    sections: detail_sections,
                    pending,
                    header_lines,
                });
            }
            let lines: Vec<Line> = {
                let ev = detail_record
                    .and_then(|record| record.events().get(index))
                    .expect("a resolved demo detail names a live event");
                let mut lines: Vec<Line> = Vec::with_capacity(ev.output.len() + 1);
                lines.push(Line::from(Span::styled(
                    format!("Model context · {} lines", ev.output.len()),
                    DetailPalette::dim().bg(bg),
                )));
                for l in &ev.output {
                    lines.push(Line::from(Span::styled(
                        l.clone(),
                        DetailPalette::body().bg(bg),
                    )));
                }
                lines
            };
            let maps = synthetic_maps(lines.len());
            Ok(DetailBuild {
                lines,
                maps,
                sections: Vec::new(),
                pending: false,
                header_lines: Vec::new(),
            })
        })();
        match built {
            Ok(built) => {
                let doc = std::sync::Arc::new(crate::execution::DetailDocument::new(
                    cache_key,
                    built.lines,
                    built.maps,
                    built.sections,
                    built.pending,
                    built.header_lines,
                ));
                if let Some(view) = app.win.details.get_mut(&detail_tab) {
                    view.cache.install_document(doc.clone());
                }
                doc
            }
            Err(kind) => {
                deferred = Some(kind);
                if let Some(view) = app.win.details.get_mut(&detail_tab) {
                    view.cache.clear();
                }
                std::sync::Arc::new(crate::execution::DetailDocument::new(
                    cache_key,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    false,
                    Vec::new(),
                ))
            }
        }
    };
    if doc.pending {
        if let Some(deadline) = playback_deadline {
            app.playback_frame = Some(
                app.playback_frame
                    .map_or(deadline, |current| current.min(deadline)),
            );
        }
    }

    #[allow(clippy::needless_late_init)]
    let fixed: u16;
    if is_round_target {
        let mut yy = body.y;
        for line in doc.header_lines.iter() {
            if yy >= body.bottom() {
                break;
            }
            let area = Rect::new(body.x, yy, body.width, 1);
            let styled = crate::execution::styled_summary_header_line(line);
            if styled.style.bg == Some(DetailPalette::ROUND_BG) {
                f.buffer_mut()
                    .set_style(area, Style::new().bg(DetailPalette::ROUND_BG));
            }
            f.render_widget(Paragraph::new(styled), area);
            yy += 1;
        }
        if file.is_some() && yy < body.bottom() {
            draw_detail_file_line(
                f,
                body,
                yy,
                bg,
                file.as_ref(),
                has_imported.then_some(pane),
                hits,
            );
            yy += 1;
        }
        fixed = yy.saturating_sub(body.y).min(body.height);
    } else if supplementary_target || turn_target.is_some() || execution_target.is_some() {
        let area = Rect::new(body.x, body.y, body.width, 1);
        let label = if turn_target.is_some() {
            "Turn"
        } else if execution_target.is_some() {
            "Execution"
        } else {
            "Session"
        };
        if turn_target.is_some() {
            f.buffer_mut()
                .set_style(area, Style::new().bg(DetailPalette::ROUND_BG));
            f.render_widget(
                Paragraph::new(Line::styled(label, DetailPalette::round_banner())),
                area,
            );
        } else {
            f.render_widget(
                Paragraph::new(Line::styled(label, DetailPalette::summary_header().bg(bg))),
                area,
            );
        }
        fixed = 1.min(body.height);
    } else {
        let buf = f.buffer_mut();
        let mut x = body.x;
        let y = body.y;
        let head = [
            (number, Style::new().fg(status_color(st)).bold()),
            (
                format!("{title}  "),
                DetailPalette::body().add_modifier(Modifier::BOLD),
            ),
            (state, Style::new().fg(status_color(st))),
            (
                spend,
                if tokens.is_some_and(|n| n > crate::data::EXPENSIVE_TOKENS) {
                    DetailPalette::pink()
                } else {
                    DetailPalette::body()
                },
            ),
            (timing, DetailPalette::dim()),
        ];
        for (text, style) in head {
            if x >= body.right() {
                break;
            }
            let room = body.right().saturating_sub(x) as usize;
            x = buf.set_stringn(x, y, &text, room, style.bg(bg)).0;
        }

        // The file link is drawn by hand so it can carry an OSC 8 hyperlink after the frame.
        if body.height >= 3 {
            let y2 = y + 1;
            if (!has_imported && !supplementary_target) || file.is_some() {
                draw_detail_file_line(
                    f,
                    body,
                    y2,
                    bg,
                    file.as_ref(),
                    has_imported.then_some(pane),
                    hits,
                );
            }
        }
        fixed = if (has_imported || supplementary_target) && body.height < 3 {
            body.height.saturating_sub(1)
        } else {
            2
        };
    }
    // Keep summary, file link and actions visible as long content scrolls.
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
    if let Some(kind) = deferred {
        app.detail_view_mut(pane).viewport.fit(0, 0);
        match kind {
            DetailPlaceholder::Blank => {}
            DetailPlaceholder::ExecutionUnavailable => {
                f.render_widget(
                    Paragraph::new("Execution unavailable").style(placeholder_style),
                    out,
                );
            }
            DetailPlaceholder::TurnUnavailable => {
                f.render_widget(
                    Paragraph::new("Turn unavailable").style(placeholder_style),
                    out,
                );
            }
        }
        return;
    }
    let fixed_lines: Vec<String> = (body.y..out.y)
        .map(|y| capture_buffer_row(f.buffer_mut(), body.x, body.right(), y))
        .collect();
    let selection_doc_key = Some(doc.key.selection.clone());
    let highlights = app.detail_search_highlights(pane);
    let (layout, show_bar) = {
        let Some(view) = app.win.details.get_mut(&detail_tab) else {
            return;
        };
        let outer = view.cache.layout(&doc, out.width);
        let show_bar = outer.content_rows > usize::from(out.height) && out.width > 1;
        let layout = if show_bar {
            view.cache.layout(&doc, out.width - 1)
        } else {
            outer
        };
        (layout, show_bar)
    };
    let Some(view) = app.win.details.get_mut(&detail_tab) else {
        return;
    };
    draw_detail_text(
        f,
        (&mut view.viewport, palette),
        pane,
        out,
        bg,
        hits,
        &doc,
        &layout,
        show_bar,
        highlights,
        selection_doc_key,
        fixed_lines,
        body,
    );
}

fn draw_flow_detail(
    f: &mut Frame,
    app: &mut App,
    pane: crate::bsp::PaneId,
    out: Rect,
    bg: Color,
    palette: &Palette,
    hits: &mut HitRects,
) {
    let doc_key = app.detail_document_key(pane, true, out.width, None);
    let snapshot = app
        .detail_session(pane)
        .and_then(|session| app.ws.get(session))
        .and_then(|record| record.snapshot());
    let Some(tab) = app.detail_tab_id(pane) else {
        return;
    };
    let Some(detail) = app.win.details.get(&tab) else {
        return;
    };
    let crate::app::DetailView { flow, .. } = detail;
    let Some(window) = flow.cache.window() else {
        return;
    };
    if out.width == 0 || out.height == 0 {
        return;
    }
    for section in &window.sections {
        if section.row < usize::from(out.height) && section.height > 0 {
            let height = section.height.min(usize::from(out.height) - section.row) as u16;
            hits.detail_section_buttons.push((
                pane,
                Rect::new(out.x, out.y + section.row as u16, out.width, height.max(1)),
                section.key.clone(),
            ));
        }
    }
    let (current_style, secondary_style) = search_highlight_styles(palette);
    let mut cache: Vec<(
        crate::session::flow::FlowPlace,
        crate::execution::DocHighlights,
    )> = Vec::new();
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(window.lines.len());
    for (index, line) in window.lines.iter().enumerate() {
        let entry = window.maps.get(index);
        let Some((place, _, line_map)) = entry else {
            lines.push(line.clone());
            continue;
        };
        let cache_index = if let Some(position) = cache.iter().position(|(known, _)| known == place)
        {
            position
        } else {
            cache.push((place.clone(), app.flow_search_highlights(place)));
            cache.len() - 1
        };
        let highlights = &cache[cache_index].1;
        if highlights.is_empty() {
            lines.push(line.clone());
        } else {
            let mut one = [line.clone()];
            crate::execution::apply_line_highlights(
                &mut one,
                std::slice::from_ref(line_map),
                highlights,
                current_style,
                secondary_style,
            );
            lines.push(one.into_iter().next().unwrap());
        }
    }
    let paragraph = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .style(Style::new().bg(bg));
    let scroll = window.scroll_rows.min(usize::from(u16::MAX)) as u16;
    f.render_widget(paragraph.scroll((scroll, 0)), out);
    if let Some(mut key) = doc_key {
        key.width = out.width;
        let layouts: Vec<Vec<crate::execution::WrappedRow>> = window
            .lines
            .iter()
            .map(|line| crate::execution::wrapped_rows(line, out.width))
            .collect();
        let heights: Vec<usize> = layouts.iter().map(Vec::len).collect();
        let starts: Vec<usize> = heights
            .iter()
            .scan(0usize, |total, &height| {
                let start = *total;
                *total += height;
                Some(start)
            })
            .collect();
        let content_rows: usize = heights.iter().sum();
        let mut rows = Vec::new();
        if out.width > 0 && !window.lines.is_empty() {
            for y in out.y..out.bottom() {
                let abs = window.scroll_rows.saturating_add(usize::from(y - out.y));
                if abs >= content_rows {
                    continue;
                }
                let index = starts
                    .partition_point(|&start| start <= abs)
                    .saturating_sub(1);
                if index >= window.lines.len()
                    || abs < starts[index]
                    || abs >= starts[index] + heights[index]
                {
                    continue;
                }
                let local = abs - starts[index];
                let Some(row) = layouts[index].get(local) else {
                    continue;
                };
                let Some((place, line_index, _)) = window.maps.get(index) else {
                    continue;
                };
                let order = snapshot
                    .and_then(|session| crate::session::flow::place_index(session, place))
                    .unwrap_or(0);
                rows.push(crate::selection::DetailSurfaceRow {
                    y,
                    place: Some(place.clone()),
                    order,
                    line: *line_index,
                    cells: row
                        .cells
                        .iter()
                        .map(|cell| crate::selection::DetailSurfaceCell {
                            x: out.x.saturating_add(cell.x),
                            width: cell.width,
                            char: cell.char_start,
                        })
                        .collect(),
                });
            }
        }
        hits.detail_surfaces.push(crate::selection::DetailSurface {
            pane,
            kind: crate::app::pane::Kind::Detail,
            key,
            rows,
            logical_lines: None,
        });
    }
}

fn draw_detail_file_line(
    f: &mut Frame,
    area: Rect,
    y: u16,
    bg: Color,
    file: Option<&std::path::PathBuf>,
    imported_pane: Option<crate::bsp::PaneId>,
    hits: &mut HitRects,
) {
    let buf = f.buffer_mut();
    let x = buf
        .set_stringn(
            area.x,
            y,
            "file ",
            area.width as usize,
            Style::new().fg(DetailPalette::DIM).bg(bg),
        )
        .0;
    if let Some(path) = file {
        let room = area.right().saturating_sub(x + 2) as usize;
        if room >= 8 {
            let full = path.display().to_string();
            let text = shorten(&full, room.min(56));
            if text != "…" {
                let text_w = UnicodeWidthStr::width(text.as_str()) as u16;
                buf.set_stringn(
                    x + 1,
                    y,
                    "↗",
                    1,
                    Style::new().fg(DetailPalette::BLUE).bg(bg),
                );
                buf.set_stringn(
                    x + 2,
                    y,
                    &text,
                    room,
                    Style::new()
                        .fg(DetailPalette::BLUE)
                        .bg(bg)
                        .add_modifier(Modifier::UNDERLINED),
                );
                hits.file_links.push(crate::app::FileLink {
                    rect: Rect::new(x + 2, y, text_w, 1),
                    url: file_url(&full),
                    imported_pane,
                    text,
                });
            }
        } else {
            buf.set_stringn(x, y, "…", 1, Style::new().fg(DetailPalette::BLUE).bg(bg));
        }
    } else {
        buf.set_stringn(
            x,
            y,
            "(none)",
            area.width.saturating_sub(x.saturating_sub(area.x)) as usize,
            Style::new().fg(DetailPalette::DIM).bg(bg),
        );
    }
}

fn append_metadata_section(
    lines: &mut Vec<Line<'static>>,
    sections: &mut Vec<crate::execution::DetailSection>,
    app: &App,
    pane: crate::bsp::PaneId,
    _palette: &Palette,
    metadata: impl FnOnce() -> Vec<Line<'static>>,
) {
    use crate::detail_settings::{SectionKind, SectionState};
    let state = app.detail_settings.state(SectionKind::Metadata);
    let default_collapsed = state == SectionState::Fold;
    let expanded = app
        .detail_view(pane)
        .and_then(|view| {
            view.viewport
                .section_expansion()
                .get(App::METADATA_SECTION_KEY)
                .copied()
        })
        .unwrap_or(state == SectionState::Open);
    let _ = default_collapsed;
    if !lines.is_empty() {
        lines.push(Line::default());
    }
    let header_line = lines.len();
    lines.push(Line::styled(
        format!("{} Metadata", if expanded { "▾" } else { "▸" }),
        DetailPalette::summary_header(),
    ));
    sections.push(crate::execution::DetailSection {
        key: App::METADATA_SECTION_KEY.to_owned(),
        line: header_line,
        collapsed: !expanded,
    });
    if expanded {
        let mut metadata_lines = metadata();
        if metadata_lines
            .first()
            .is_some_and(|line| line.to_string().trim() == "Metadata")
        {
            metadata_lines.remove(0);
        }
        for mut line in metadata_lines {
            if line.style.fg.is_none() {
                line.style = line.style.fg(DetailPalette::BODY);
            }
            for span in &mut line.spans {
                if span.style.fg.is_none() {
                    span.style = span.style.fg(DetailPalette::BODY);
                }
            }
            lines.push(line);
        }
    }
}

fn synthetic_maps(count: usize) -> Vec<crate::execution::LineMap> {
    (0..count)
        .map(|_| crate::execution::LineMap::synthetic())
        .collect()
}

fn pad_maps(maps: &mut Vec<crate::execution::LineMap>, len: usize) {
    while maps.len() < len {
        maps.push(crate::execution::LineMap::synthetic());
    }
    maps.truncate(len);
}

fn search_highlight_styles(palette: &Palette) -> (Style, Style) {
    let current = Style::new()
        .fg(palette.background)
        .bg(palette.accent)
        .add_modifier(Modifier::BOLD);
    let secondary = Style::new()
        .fg(palette.accent)
        .bg(tint(palette.accent, palette.raised, 0.72))
        .add_modifier(Modifier::UNDERLINED);
    (current, secondary)
}

fn detail_line_style_at(line: &Line<'static>, target: usize) -> Style {
    let mut start = 0usize;
    for span in &line.spans {
        let end = start + span.content.chars().count();
        if target >= start && target < end {
            return Style::default().patch(line.style).patch(span.style);
        }
        start = end;
    }
    Style::default().patch(line.style)
}

fn paint_detail_row(
    buf: &mut Buffer,
    out: Rect,
    y: u16,
    line: &Line<'static>,
    row: &crate::execution::WrappedRow,
    x0: u16,
    styled: Option<&Line<'static>>,
) {
    let mut cells = row.cells.iter();
    let mut next = cells.next();
    let mut char_index = 0usize;
    for span in &line.spans {
        for symbol in span.content.graphemes(true) {
            let chars = symbol.chars().count();
            let start = char_index;
            let end = start + chars;
            char_index = end;
            let Some(cell) = next else { return };
            if cell.char_start != start || cell.char_end != end {
                continue;
            }
            next = cells.next();
            if cell.width == 0 || symbol.contains(char::is_control) {
                continue;
            }
            let style = if let Some(styled) = styled {
                detail_line_style_at(styled, start)
            } else {
                Style::default().patch(line.style).patch(span.style)
            };
            let x = x0.saturating_add(cell.x);
            if x >= out.right() || y < out.y || y >= out.bottom() {
                continue;
            }
            let symbol = if symbol.is_empty() { " " } else { symbol };
            buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }
}

fn paint_detail_document(
    buf: &mut Buffer,
    out: Rect,
    bg: Color,
    doc: &crate::execution::DetailDocument,
    layout: &crate::execution::DetailLayout,
    scroll: usize,
    (highlights, current_style, secondary_style): (&crate::execution::DocHighlights, Style, Style),
) {
    buf.set_style(out, Style::new().bg(bg));
    if out.width == 0 || out.height == 0 || doc.lines.is_empty() {
        return;
    }
    for row_offset in 0..out.height {
        let abs = scroll.saturating_add(usize::from(row_offset));
        if abs >= layout.content_rows {
            break;
        }
        let index = layout
            .starts
            .partition_point(|&start| start <= abs)
            .saturating_sub(1);
        if index >= doc.lines.len() {
            continue;
        }
        let Some(&start) = layout.starts.get(index) else {
            continue;
        };
        let Some(&height) = layout.heights.get(index) else {
            continue;
        };
        if height == 0 || abs < start || abs >= start.saturating_add(height) {
            continue;
        }
        let local = abs - start;
        let Some(row) = layout.rows.get(index).and_then(|rows| rows.get(local)) else {
            continue;
        };
        let y = out.y.saturating_add(row_offset);
        let line = &doc.lines[index];
        if let Some(line_bg) = line.style.bg {
            if line_bg != bg {
                buf.set_style(Rect::new(out.x, y, out.width, 1), Style::new().bg(line_bg));
            }
        }
        let map = doc.maps.get(index);
        let highlighted = map.is_some_and(|map| {
            !highlights.is_empty()
                && highlights
                    .spans(map.block)
                    .is_some_and(|spans| !spans.is_empty())
        });
        if highlighted {
            let map = map.expect("checked above");
            let mut one = [line.clone()];
            crate::execution::apply_line_highlights(
                &mut one,
                std::slice::from_ref(map),
                highlights,
                current_style,
                secondary_style,
            );
            paint_detail_row(buf, out, y, line, row, out.x, Some(&one[0]));
        } else {
            paint_detail_row(buf, out, y, line, row, out.x, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_detail_text(
    f: &mut Frame,
    (viewport_state, palette): (&mut crate::app::TextViewport, Palette),
    pane: crate::bsp::PaneId,
    mut out: Rect,
    bg: Color,
    hits: &mut HitRects,
    doc: &crate::execution::DetailDocument,
    layout: &crate::execution::DetailLayout,
    show_bar: bool,
    highlights: crate::execution::DocHighlights,
    mut doc_key: Option<crate::selection::DetailDocKey>,
    fixed_lines: Vec<String>,
    content: Rect,
) {
    let (current_style, secondary_style) = search_highlight_styles(&palette);
    if show_bar {
        out.width -= 1;
    }
    let viewport = usize::from(out.height);
    let content_height = layout.content_rows;
    let max_scroll = content_height.saturating_sub(viewport);
    viewport_state.fit(out.height, max_scroll);
    let focused_span = viewport_state.focused_section().and_then(|key| {
        let section = doc.sections.iter().find(|section| section.key == key)?;
        let height = layout.heights.get(section.line).copied()?;
        if height == 0 {
            return None;
        }
        // Keep the header and leading content rows visible after a keyboard toggle.
        let follow_lines = if section.collapsed { 1 } else { 2 };
        let follow: usize = layout
            .heights
            .iter()
            .skip(section.line + 1)
            .take(follow_lines)
            .sum();
        Some((
            layout.heights[..section.line].iter().sum::<usize>(),
            height + follow,
        ))
    });
    let search_target = viewport_state.search_match.take();
    let mut desired_search_scroll = None;
    if let Some(target) = search_target.as_ref() {
        if let Some((line_index, char_index)) = crate::execution::locate_match(&doc.maps, target) {
            if let (Some(&start), Some(&height)) = (
                layout.starts.get(line_index),
                layout.heights.get(line_index),
            ) {
                if height > 0 {
                    let row = start + layout.row_for_char(line_index, char_index);
                    let current = usize::from(viewport_state.scroll_value()).min(max_scroll);
                    let visible_end = current.saturating_add(viewport);
                    if row < current || row >= visible_end {
                        desired_search_scroll =
                            Some(row.saturating_sub((viewport / 3).max(1)).min(max_scroll));
                    } else {
                        desired_search_scroll = Some(current);
                    }
                }
            }
        }
    }
    let scroll = if let Some(desired) = desired_search_scroll {
        viewport_state.set_scroll(desired.min(max_scroll).min(usize::from(u16::MAX)) as u16);
        viewport_state.clear_reveal_focused();
        viewport_state.scroll_value()
    } else {
        viewport_state.reveal_section(focused_span, viewport)
    };
    if !doc.sections.is_empty() && out.width > 0 && out.height > 0 {
        let scroll = usize::from(scroll);
        let visible_end = scroll + usize::from(out.height);
        for section in &doc.sections {
            let Some(&start) = layout.starts.get(section.line) else {
                continue;
            };
            let Some(&height) = layout.heights.get(section.line) else {
                continue;
            };
            if height == 0 {
                continue;
            }
            let end = start + height;
            let visible_start = start.max(scroll);
            let visible_end = end.min(visible_end);
            if visible_start < visible_end {
                let y = out.y + (visible_start - scroll) as u16;
                let height = (visible_end - visible_start) as u16;
                hits.detail_section_buttons.push((
                    pane,
                    Rect::new(out.x, y, out.width, height),
                    section.key.clone(),
                ));
            }
        }
    }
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
    paint_detail_document(
        f.buffer_mut(),
        out,
        bg,
        doc,
        layout,
        usize::from(scroll),
        (&highlights, current_style, secondary_style),
    );
    if let Some(key) = doc_key.as_mut() {
        key.width = out.width;
        let fixed_count = fixed_lines.len();
        let mut rows = Vec::new();
        for (index, text) in fixed_lines.iter().enumerate() {
            let y = content.y.saturating_add(index as u16);
            if y >= content.bottom() {
                break;
            }
            rows.push(crate::selection::DetailSurfaceRow {
                y,
                place: None,
                order: 0,
                line: index,
                cells: fixed_line_cells(text, content.x),
            });
        }
        if out.width > 0 && !doc.lines.is_empty() {
            let scroll = usize::from(scroll);
            for y in out.y..out.bottom() {
                let abs = scroll.saturating_add(usize::from(y - out.y));
                if abs >= layout.content_rows {
                    continue;
                }
                let index = layout
                    .starts
                    .partition_point(|&start| start <= abs)
                    .saturating_sub(1);
                if index >= doc.lines.len() {
                    continue;
                }
                let Some(&start) = layout.starts.get(index) else {
                    continue;
                };
                let Some(&height) = layout.heights.get(index) else {
                    continue;
                };
                if height == 0 || abs < start || abs >= start.saturating_add(height) {
                    continue;
                }
                let local = abs - start;
                let Some(row) = layout.rows.get(index).and_then(|rows| rows.get(local)) else {
                    continue;
                };
                rows.push(crate::selection::DetailSurfaceRow {
                    y,
                    place: None,
                    order: 0,
                    line: fixed_count + index,
                    cells: row
                        .cells
                        .iter()
                        .map(|cell| crate::selection::DetailSurfaceCell {
                            x: out.x.saturating_add(cell.x),
                            width: cell.width,
                            char: cell.char_start,
                        })
                        .collect(),
                });
            }
        }
        hits.detail_surfaces.push(crate::selection::DetailSurface {
            pane,
            kind: crate::app::pane::Kind::Detail,
            key: key.clone(),
            rows,
            logical_lines: Some(crate::selection::DetailSurfaceText {
                fixed: fixed_lines,
                body: doc.logical_lines.clone(),
            }),
        });
    }
}

fn capture_buffer_row(buffer: &ratatui::buffer::Buffer, x0: u16, right: u16, y: u16) -> String {
    let mut x = x0;
    let mut out = String::new();
    while x < right {
        let symbol = buffer[(x, y)].symbol();
        out.push_str(symbol);
        let width = UnicodeWidthStr::width(symbol).max(1) as u16;
        x = x.saturating_add(width.min(right - x));
    }
    out.trim_end_matches(' ').to_owned()
}

fn fixed_line_cells(text: &str, x0: u16) -> Vec<crate::selection::DetailSurfaceCell> {
    let mut cells = Vec::new();
    let mut x = 0u16;
    let mut char_index = 0usize;
    for symbol in unicode_segmentation::UnicodeSegmentation::graphemes(text, true) {
        let width = UnicodeWidthStr::width(symbol).max(1) as u16;
        cells.push(crate::selection::DetailSurfaceCell {
            x: x0.saturating_add(x),
            width,
            char: char_index,
        });
        x = x.saturating_add(width);
        char_index += symbol.chars().count();
    }
    cells
}

fn draw_keys(f: &mut Frame, app: &App, area: Rect) {
    use crate::app::pane::Kind;
    use KeyCode::*;

    let ctrl = KeyModifiers::CONTROL;
    let alt = KeyModifiers::ALT;
    let shift = KeyModifiers::SHIFT;
    let none = KeyModifiers::NONE;
    let hint = |code, modifiers| app.shortcuts.hint(code, modifiers);
    let mut hints = vec![(hint(F(12), none), "Settings")];
    let kind = app.kind_in(app.win.layout.focus());
    if !matches!(kind, Kind::Notepad | Kind::Empty) {
        hints.push((hint(Char('q'), ctrl.union(shift)), "Quit"));
        if !matches!(
            kind,
            Kind::Wall | Kind::SessionTab(_) | Kind::Shell(_) | Kind::Empty
        ) {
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
        Kind::Empty | Kind::Notepad => {}
        Kind::Changes => {
            if app.changes.diff.is_some() {
                hints.push((hint(Esc, none), "Close diff"));
                hints.push(("j/k".to_owned(), "Scroll"));
                hints.push((hint(Char('v'), none), "Single/side view"));
                hints.push((hint(Char('e'), none), "Edit file"));
            } else {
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
            hints.push((hint(Char('g'), alt), "Changes"));
        }
    }

    hints.extend([
        (hint(Char('r'), ctrl), "New shell"),
        (hint(Char('g'), ctrl), "Session"),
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

fn draw_bottom_bar(f: &mut Frame, app: &App, area: Rect, hits: &mut HitRects) {
    let palette = app.theme.palette();
    if let Some(feedback) = &app.feedback {
        let color = if feedback.contains("unavailable")
            || feedback.contains("failed")
            || feedback.contains("External change")
            || feedback.starts_with("Cannot")
        {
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
    let mut area = area;
    if app.playback().is_some() && !app.show_timeline {
        area.width -= timeline_toggle(f, app, area, hits).width;
    }
    if let Some(message) = app.ws.discovery_error() {
        f.render_widget(Paragraph::new(message), area);
        return;
    }
    let mut x = area.x;
    if let Some(git) = app.git_repository.as_ref().and_then(git_checkout_label) {
        let width = UnicodeWidthStr::width(git.as_str()).min(usize::from(area.width));
        if width > 0 {
            let rect = Rect::new(x, area.y, width as u16, 1);
            f.render_widget(
                Paragraph::new(trunc(&git, width)).style(Style::new().fg(palette.muted)),
                rect,
            );
            x = rect.right();
            if x < area.right() {
                x += 1;
            }
        }
    }
    let focused_record = app
        .inspected_record()
        .filter(|record| record.bottom_status_available());
    if let (Some(record), Some(snapshot)) =
        (focused_record, focused_record.and_then(|r| r.snapshot()))
    {
        let free = area.right().saturating_sub(x);
        if free > 0 {
            draw_session_bottom_status(f, app, record, snapshot, area, x, free, &palette, hits);
        }
    }
}

#[derive(Clone)]
struct BottomStatusSegment {
    text: String,
    clickable: bool,
    optional: Option<u8>,
    title: bool,
}

#[allow(clippy::too_many_arguments)]
fn draw_session_bottom_status(
    f: &mut Frame,
    app: &App,
    record: &crate::app::SessionRecord,
    snapshot: &crate::session::Session,
    area: Rect,
    x: u16,
    free: u16,
    palette: &Palette,
    hits: &mut HitRects,
) {
    let adapter = snapshot
        .source
        .split_once(':')
        .map_or("session", |(name, _)| name);
    let resolved = snapshot.resolved_title();
    let title = if resolved.is_available() {
        resolved
    } else {
        app.ws.index_title(record)
    };
    let title_text = display_title(&title);
    let id = snapshot.native_id().map(crate::session::short_session_id);
    let clickable_id = id.is_some() && record.recording_path().is_some();
    let span = snapshot.recorded_span();
    let start_text = span.map(|span| crate::session::recorded_start_label(span.start));
    let duration_text = span.and_then(crate::session::recorded_duration_label);

    let mut segments = Vec::new();
    let mut push = |text: String, clickable: bool, optional: Option<u8>, title: bool| {
        if !text.is_empty() {
            segments.push(BottomStatusSegment {
                text,
                clickable,
                optional,
                title,
            });
        }
    };
    if let Some(live) = record.live() {
        push(
            format!("{}{} · ", adapter, live.status),
            false,
            Some(3),
            false,
        );
    } else {
        push(format!("{adapter} · "), false, Some(6), false);
    }
    if let Some(id) = &id {
        push(id.clone(), clickable_id, None, false);
        push(" · ".to_owned(), false, None, false);
    }
    push(title_text.clone(), false, None, true);
    if let Some(start) = &start_text {
        push(format!(" · {start}"), false, None, false);
    }
    if let Some(duration) = &duration_text {
        push(format!(" · {duration}"), false, None, false);
    }

    let width_of = |segments: &[BottomStatusSegment]| -> usize {
        segments
            .iter()
            .map(|segment| UnicodeWidthStr::width(segment.text.as_str()))
            .sum()
    };
    let budget = usize::from(free);
    // Drop optional decoration in priority order.
    loop {
        if width_of(&segments) <= budget {
            break;
        }
        let removable = segments
            .iter()
            .enumerate()
            .filter_map(|(index, segment)| segment.optional.map(|priority| (priority, index)))
            .max_by_key(|(priority, _)| *priority);
        let Some((_, index)) = removable else {
            break;
        };
        segments.remove(index);
    }
    // Keep identity, title and mode before secondary timing fields.
    for predicate in [
        (|segment: &BottomStatusSegment| segment.text.ends_with(" min"))
            as fn(&BottomStatusSegment) -> bool,
        |segment: &BottomStatusSegment| {
            segment.text.starts_with(" · 2")
                && segment.text.chars().filter(|c| *c == '/').count() == 4
        },
    ] {
        if width_of(&segments) > budget {
            if let Some(index) = segments.iter().position(predicate) {
                segments.remove(index);
            }
        }
    }
    // Trim title to fit rather than hiding identity first.
    if width_of(&segments) > budget {
        if let Some(index) = segments.iter().position(|segment| segment.title) {
            let others: usize =
                width_of(&segments) - UnicodeWidthStr::width(segments[index].text.as_str());
            let room = budget.saturating_sub(others);
            let suffix = if segments
                .get(index + 1)
                .is_some_and(|segment| segment.text.starts_with(" · "))
            {
                " · "
            } else {
                ""
            };
            let suffix_w = UnicodeWidthStr::width(suffix);
            if room <= suffix_w + 1 {
                segments.remove(index);
            } else {
                let available = room - suffix_w;
                let shown = trunc(&title_text, available);
                segments[index].text = format!("{shown}{suffix}");
            }
        }
    }
    // A narrow terminal may not have room for every status field.
    while width_of(&segments) > budget {
        let removable = segments
            .iter()
            .enumerate()
            .rev()
            .find(|(_, segment)| !segment.clickable && segment.text != " · ");
        let Some((index, _)) = removable else {
            break;
        };
        if Some(segments[index].text.as_str()) == id.as_deref() {
            break;
        }
        segments.remove(index);
    }
    while segments.last().is_some_and(|segment| segment.text == " · ") {
        segments.pop();
    }
    if let Some(last) = segments.last_mut() {
        if !last.clickable && last.text.ends_with(" · ") {
            last.text.truncate(last.text.len() - 3);
        }
    }
    let total = width_of(&segments);
    if total > budget {
        return;
    }
    let mut cursor = area.right().saturating_sub(total as u16);
    for segment in &segments {
        let width = UnicodeWidthStr::width(segment.text.as_str()) as u16;
        if cursor < x || cursor.saturating_add(width) > area.right() {
            break;
        }
        let style = if segment.clickable {
            Style::new()
                .fg(palette.accent)
                .bg(palette.background)
                .add_modifier(Modifier::UNDERLINED)
        } else {
            Style::new().fg(palette.muted).bg(palette.background)
        };
        if segment.clickable {
            hits.session_path_buttons
                .push((record.id(), Rect::new(cursor, area.y, width, 1)));
        }
        f.buffer_mut()
            .set_stringn(cursor, area.y, &segment.text, width as usize, style);
        cursor = cursor.saturating_add(width);
    }
    let _ = area.x;
}

fn display_title(title: &crate::session::SessionTitle) -> String {
    title.normalized_text().unwrap_or_else(|| "Untitled".into())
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
/// Green is the Detail palette's, so Changes and Detail agree.
const CHANGES_GREEN: Color = DetailPalette::GREEN;
const FILE_GLYPH: &str = "\u{f044}";

/// Tiles and the diff window follow the pane border style: plain lines
/// under modern borders, rounded under vintage.
fn changes_border_type(app: &App) -> BorderType {
    if app.border_style == crate::appearance::BorderStyle::Modern {
        BorderType::Plain
    } else {
        BorderType::Rounded
    }
}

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
            .border_type(changes_border_type(app))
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
                Style::new().fg(CHANGES_GREEN),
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
        Token::Keyword => base.fg(DetailPalette::BLUE),
        Token::String => base.fg(Color::Rgb(196, 205, 140)),
        Token::Comment => base.fg(DetailPalette::DIM).italic(),
        Token::Number => base.fg(Color::Rgb(232, 176, 120)),
        Token::Type => base.fg(DetailPalette::PINK),
        Token::Function => base.fg(DetailPalette::REFERENCE),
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
        .border_type(changes_border_type(app))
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
    // Comparison info first, repo path last: a long path (macOS temp dirs,
    // Windows runner homes) truncates instead of pushing HEAD off-screen.
    let header = format!(
        " HEAD → working tree  ·  +{added} −{removed}  ·  {}",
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
        app.switch_wall_mode_in(app.view().id(), WallMode::Context);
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
        for (line, _label) in [
            (
                r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"start"}}"#,
                "input",
            ),
            (
                r#"{"type":"token_usage_record","payload":{"response_id":"a","usage":{}}}"#,
                "round-a",
            ),
            (
                r#"{"type":"token_usage_record","payload":{"response_id":"b","usage":{},"outcome":"failed"}}"#,
                "round-b",
            ),
            (
                r#"{"type":"token_usage_record","payload":{"response_id":"c","usage":{},"outcome":"cancelled"}}"#,
                "round-c",
            ),
            (
                r#"{"type":"response_item","payload":{"type":"message","role":"user","content":"next"}}"#,
                "next",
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
        }
        assert_eq!(app.view().slots, 3);
        let palette = app.theme.palette();
        for size in Size::ALL {
            app.view_mut().size = size;
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let buf = terminal.backend().buffer();
            let expected = [(0usize, "●", " "), (1, "●", "✗"), (2, "●", "⊘")];
            for (index, dot, suffix) in expected {
                let r = app
                    .hits
                    .blocks
                    .iter()
                    .find(|(slot, _)| *slot == index)
                    .expect("round brick")
                    .1;
                let x = r.x + (r.width - 1) / 2;
                let color = palette.interval(index, Tone::Medium);
                let other = if index == 1 { "⊗" } else { suffix };
                if size == Size::Micro {
                    assert_eq!(buf[(x, r.y)].symbol(), if index == 0 { dot } else { other });
                } else {
                    assert_eq!(buf[(x, r.y)].symbol(), dot);
                    assert_eq!(buf[(x + 1, r.y)].symbol(), suffix);
                }
                assert_eq!(buf[(x, r.y)].fg, color, "round {index} interval");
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
        let expected_wall = app.wall_ids().len();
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
        assert_eq!(all.len(), expected_wall);
        assert_eq!(all.len(), 42);
        for top in [0, 2, 6, 8] {
            let visible = render(40, top);
            assert!(!visible.is_empty());
            for (i, cell) in visible {
                assert_eq!(cell, all[i].1, "round {}", i + 1);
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
            let second = app.hits.blocks[1].1;
            assert_eq!(buf[(second.x, second.y)].bg, bg);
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
        assert_eq!(app.view().slots, 4);
        for (i, title, body) in [
            (0, "#1 Round 01 · Unavailable", "checking"),
            (
                1,
                "#2 Round 02 · Unavailable",
                "Response content unavailable",
            ),
            (
                2,
                "#3 Round 03 · Unavailable",
                "Response content unavailable",
            ),
            (
                3,
                "#4 Round 04 · Unavailable",
                "Response content unavailable",
            ),
        ] {
            app.view_mut().sel = Some(i);
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let screen = terminal.backend().to_string();
            assert!(screen.contains(title) && screen.contains(body), "{screen}");
            assert!(!screen.contains("Model inference"), "{screen}");
            assert!(!screen.contains("Response recorded"), "{screen}");
            if i == 0 {
                assert!(screen.contains("▾ Progress"), "{screen}");
            }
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
            let mut terminal = Terminal::new(TestBackend::new(width, 100)).unwrap();
            let mut draw = |app: &mut App, index| {
                app.view_mut().sel = Some(index);
                terminal
                    .draw(|f| {
                        draw_detail_tab(f, app, 0, f.area(), Color::Black, &mut HitRects::default())
                    })
                    .unwrap();
                terminal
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
                    .join("\n")
                    .replace(['█', '│'], " ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            assert_eq!(app.view().slots, 2);
            app.detail_view_mut(0).pinned = None;
            app.detail_view_mut(0).viewport.metadata = false;
            let model = draw(&mut app, 0);
            for token in [
                "#1 Round 01 · Unavailable",
                "7 output · partial",
                "User",
                "Question",
                "Final Answer",
                "Ready",
            ] {
                assert!(model.contains(token), "{model}");
            }
            assert!(!model.contains("Response recorded"), "{model}");
            assert!(!model.contains("400 ms"));
            assert!(!model.contains("Observed ·"));
            assert!(!model.contains("Sampled through"));
            assert!(!model.contains("Response ID r"));
            app.detail_view_mut(0).viewport.metadata = true;
            let meta = draw(&mut app, 0);
            for token in [
                "Metadata",
                "Activity ID",
                "Response ID r",
                "Sampled through history sequence 1",
                "Sampled input to accounting",
                "First output ·",
                "Observed 2026-01-01",
                "Tokens · 7 output",
            ] {
                assert!(meta.contains(token), "{meta}");
            }
            app.detail_view_mut(0).viewport.metadata = false;
            let only_usage = draw(&mut app, 1);
            for token in [
                "#2 Round 02 · Unavailable",
                "Unavailable",
                "Response content unavailable",
            ] {
                assert!(only_usage.contains(token), "{only_usage}");
            }
            assert!(
                only_usage.contains("Response unavailable")
                    || (only_usage.contains("Response") && only_usage.contains("unavailable")),
                "{only_usage}"
            );
            assert!(!only_usage.contains('≈'));
            app.detail_view_mut(0).viewport.metadata = true;
            let meta = draw(&mut app, 1);
            assert!(meta.contains("Metadata"), "{meta}");
            assert!(meta.contains("Response ID next"), "{meta}");
            assert!(
                meta.contains("Usage · partial · some fields missing"),
                "{meta}"
            );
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
        assert_eq!(app.view().slots, 1);
        for width in [84, 36] {
            let mut terminal = Terminal::new(TestBackend::new(width, 160)).unwrap();
            app.view_mut().sel = Some(0);
            let draw = |app: &mut App, terminal: &mut Terminal<TestBackend>| {
                let mut hits = HitRects::default();
                terminal
                    .draw(|f| draw_detail_tab(f, app, 0, f.area(), Color::Black, &mut hits))
                    .unwrap();
                hits
            };
            let hits = draw(&mut app, &mut terminal);
            for (_, _, key) in hits
                .detail_section_buttons
                .iter()
                .filter(|(_, _, key)| key.contains("Supplementary"))
            {
                let expanded = app
                    .detail_view(0)
                    .and_then(|view| view.viewport.section_expansion().get(key))
                    .copied()
                    .unwrap_or(false);
                if !expanded {
                    app.toggle_detail_section(0, key);
                }
            }
            draw(&mut app, &mut terminal);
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
            assert!(screen.contains("Round 01 ·"), "{screen}");
            assert!(screen.contains("Codex expression"), "{screen}");
            assert!(screen.contains("text(await run())"), "{screen}");
            assert!(!screen.contains("Unresolved Result"), "{screen}");
            assert!(!screen.contains("first"), "{screen}");
            assert!(!screen.contains("second"), "{screen}");
            assert!(!screen.contains("Supplementary"), "{screen}");
            assert!(!screen.contains("Wall time 1.5 seconds"), "{screen}");
            assert!(!screen.contains("exit_code"), "{screen}");
            app.detail_view_mut(0).viewport.metadata = true;
            draw(&mut app, &mut terminal);
            let meta = terminal
                .backend()
                .buffer()
                .content
                .chunks(width as usize)
                .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
                .collect::<Vec<_>>()
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            assert!(meta.contains("Activity ID"), "{meta}");
            assert!(meta.contains("1.500 s"), "{meta}");
            assert!(meta.contains("exit_code"), "{meta}");
            app.detail_view_mut(0).viewport.metadata = false;
        }
    }

    #[test]
    fn imported_detail_links_and_evidence_follow_the_selected_activity() {
        use crate::session::Ingestor;
        use serde_json::json;
        let mut reader =
            Ingestor::new("codex", std::path::Path::new("tests/fixtures/codex.jsonl")).unwrap();
        for row in [
            json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"setup","input":"text(1)"}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"shell","type":"CommandExecution","call_id":"setup","command":["sh","-c","cat ui.rs"],"cwd":"src","parsed_cmd":[{"path":"ui.rs"}],"aggregated_output":"example output","exit_code":0,"status":"completed","duration_ms":42}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"id":"change","type":"FileChange","changes":{"../elsewhere.rs":{"type":"update","unified_diff":"+changed"}}}}}),
        ] {
            reader.push(format!("{row}\n").as_bytes());
        }
        let mut app = App::from_session(reader.finish());
        let mut terminal = Terminal::new(TestBackend::new(84, 90)).unwrap();
        app.view_mut().sel = Some(0);
        {
            let mut hits = HitRects::default();
            terminal
                .draw(|f| draw_detail_tab(f, &mut app, 0, f.area(), Color::Black, &mut hits))
                .unwrap();
            let keys: Vec<String> = hits
                .detail_section_buttons
                .iter()
                .filter(|(_, _, key)| key.contains("Supplementary"))
                .map(|(_, _, key)| key.clone())
                .collect();
            for key in keys {
                app.toggle_detail_section(0, &key);
            }
        }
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
        for token in ["#1 Round 01", "cat ui.rs"] {
            assert!(initial.contains(token), "{initial}");
        }
        assert!(!initial.contains("Model inference"), "{initial}");
        assert!(!initial.contains("Metadata"), "{initial}");
        for excluded in ["+changed", "Supplementary", "example output"] {
            assert!(!initial.contains(excluded), "{initial}");
        }
        let supplementary =
            crate::session::supplementary_document(app.snapshot().expect("session snapshot"));
        assert!(supplementary.contains("+changed"), "{supplementary}");
        assert!(!initial.contains("Raw record"));
        assert!(!initial.contains("Working directory"));
        let link = &app.hits.file_links[0];
        assert!(link.url.ends_with("/src/ui.rs"));
        assert_eq!(link.imported_pane, Some(0));
        app.detail_view_mut(0).viewport.metadata = true;
        let metadata = render(&mut app);
        assert!(metadata.contains("Activity ID"), "{metadata}");
        assert!(metadata.contains("Working directory"), "{metadata}");
        assert!(metadata.contains("src"), "{metadata}");
        let metadata_copy = app.detail_copy_markdown(0).unwrap();
        assert!(metadata_copy.contains("example output"), "{metadata_copy}");
    }

    #[test]
    fn imported_workspace_retains_controls_and_status() {
        let s = crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
        let mut app = App::from_session(s);
        app.open_prompt_workspace();
        let checkout = crate::session::Repository {
            branch: Some("main".into()),
            head: Some("aaaa111122223333444455556666777788889999".into()),
            ..Default::default()
        };
        app.git_repository = Some(checkout);
        for width in [120, 80, 60, 40, 24, 12] {
            let mut terminal = Terminal::new(TestBackend::new(width, 18)).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
            let row: String = (0..width)
                .map(|x| terminal.backend().buffer()[(x, 17)].symbol())
                .collect();
            assert!(!row.contains("Ollama") && !row.contains("p1"));
            assert!(
                !row.contains("Provider")
                    && !row.contains("Model")
                    && !row.contains("Profile")
                    && !row.contains("Prv")
                    && !row.contains("Mdl")
                    && !row.contains("Prf"),
                "{row}"
            );
            assert!(!row.contains("diagnostics"), "{row}");
            assert!(!row.contains("read only"), "{row}");
            assert!(
                !row.contains(&format!("1/{}", app.wall_ids().len())),
                "{row}"
            );
            if width >= 40 {
                assert!(row.starts_with("main · aaaa111"), "{width}: {row}");
            }
            if width == 120 {
                let span = app.snapshot().unwrap().recorded_span().unwrap();
                let start = crate::session::recorded_start_label(span.start);
                let duration = crate::session::recorded_duration_label(span).unwrap();
                assert!(row.contains(&start), "{row}");
                assert!(row.contains(&duration), "{row}");
                assert!(!app.hits.session_path_buttons.is_empty());
                let screen = terminal.backend().to_string();
                for name in ["Edit", "Clean", "Restore"] {
                    assert!(screen.contains(name))
                }
                assert!(!screen.contains("Follow · Execution"));
                assert!(!screen.contains("OpenAI"));
                assert!(!screen.contains("Provider:"));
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
            app.border_style = crate::appearance::BorderStyle::Vintage;
            let checkout = crate::session::Repository {
                branch: Some("main".into()),
                head: Some("aaaa111122223333444455556666777788889999".into()),
                ..Default::default()
            };
            app.git_repository = Some(checkout);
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
            assert!(row(&terminal, 11).starts_with("main · aaaa111"));
            assert!(!terminal.backend().to_string().contains("nothing to resize"));
            app.show_bottom_bar = false;
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            assert_eq!(app.hits.pane_rects[0].1.height, 10);
        }
    }

    #[test]
    fn bottom_bar_has_git_label_and_no_dropdowns_at_supported_widths() {
        for width in [40, 60, 120] {
            let mut app = App::new();
            let checkout = crate::session::Repository {
                branch: Some("main".into()),
                head: Some("aaaa111122223333444455556666777788889999".into()),
                ..Default::default()
            };
            app.git_repository = Some(checkout);
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            terminal.draw(|frame| draw(frame, &mut app)).unwrap();
            let text: String = (0..width)
                .map(|x| terminal.backend().buffer()[(x, 11)].symbol())
                .collect();
            assert!(
                !text.contains(" text ") && !text.contains(" emoji "),
                "{text}"
            );
            assert!(!text.trim().is_empty(), "{text}");
            assert!(text.starts_with("main · aaaa111"), "{text}");
            for value in ["Ollama", "--", "p1"] {
                assert!(!text.contains(value), "{text}");
            }
            for label in ["Provider", "Model", "Profile", "Prv", "Mdl", "Prf"] {
                assert!(!text.contains(label), "{text}");
            }
            for metric in [
                "events", "fps", "frames", "draw", "CPU", "scroll", "wake", "live",
            ] {
                assert!(!text.contains(metric), "{text}");
            }
        }
    }

    #[test]
    fn bottom_bar_places_git_label_before_status_and_keeps_feedback() {
        let s = crate::session::import("codex", std::path::Path::new("tests/fixtures/codex.jsonl"))
            .unwrap();
        let mut app = App::from_session(s);
        let checkout = crate::session::Repository {
            branch: Some("main".into()),
            head: Some("aaaa111122223333444455556666777788889999".into()),
            ..Default::default()
        };
        app.git_repository = Some(checkout);
        let mut terminal = Terminal::new(TestBackend::new(160, 24)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let row = |terminal: &Terminal<TestBackend>, y: u16| -> String {
            (0..160)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect()
        };
        let bottom = row(&terminal, 23);
        assert!(bottom.starts_with("main · aaaa111"), "{bottom}");
        assert!(bottom.contains("codex"), "{bottom}");
        let after_label = &bottom["main · aaaa111".len()..];
        assert!(after_label.contains("codex"), "{bottom}");
        assert!(
            !bottom.contains("Provider") && !bottom.contains("Profile"),
            "{bottom}"
        );
        app.show_feedback("Copied recording path");
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let feedback = row(&terminal, 23);
        assert!(
            feedback.trim_start().starts_with("Copied recording path"),
            "{feedback}"
        );
    }

    #[test]
    fn display_settings_toggle_each_bar_and_reclaim_its_row() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        app.border_style = crate::appearance::BorderStyle::Vintage;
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
    fn theme_settings_cycle_pane_border_style() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let press = |app: &mut App, code| {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
        };
        press(&mut app, KeyCode::F(12));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.settings_page, SettingsPage::Theme);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("Pane border style"));
        assert_eq!(app.border_style, crate::appearance::BorderStyle::Modern);
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.border_style, crate::appearance::BorderStyle::Vintage);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("vintage"));
        press(&mut app, KeyCode::Esc);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let pane = app.hits.pane_rects[0].1;
        assert_eq!(terminal.backend().buffer()[(pane.x, pane.y)].symbol(), "╭");
        press(&mut app, KeyCode::F(12));
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.border_style, crate::appearance::BorderStyle::Modern);
        press(&mut app, KeyCode::Esc);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let pane = app.hits.pane_rects[0].1;
        assert_ne!(terminal.backend().buffer()[(pane.x, pane.y)].symbol(), "┌");
        assert_ne!(terminal.backend().buffer()[(pane.x, pane.y)].symbol(), "╭");
    }

    #[test]
    fn custom_session_background_and_selection_are_visible_in_emoji_mode() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        app.border_style = crate::appearance::BorderStyle::Vintage;
        app.border_focused_color = None;
        app.border_unfocused_color = None;
        app.demo_mut().unwrap().arrived = 1; // Seed a context brick for the rendering fixture.
        app.glyphs = Glyphs::Emoji;
        app.view_mut().sel = Some(0);
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.handle_key(KeyEvent::new(KeyCode::F(12), KeyModifiers::NONE), 24);
        // Settings pages are Shortcuts, Display, Theme, Session, Data & Storage,
        // Monitoring, Recording, Editor.
        for _ in 0..5 {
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
    fn narrow_screen_shows_metrics_above_the_wall_and_git_label_below() {
        let mut app = App::new();
        app.glyphs = Glyphs::Emoji;
        let checkout = crate::session::Repository {
            branch: Some("main".into()),
            head: Some("aaaa111122223333444455556666777788889999".into()),
            ..Default::default()
        };
        app.git_repository = Some(checkout);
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
        assert!(!row(&terminal, 11).contains(" emoji "));
        assert!(row(&terminal, 11).starts_with("main · aaaa111"));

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
        assert!(!row(&terminal, 11).contains(" text "));
    }

    #[test]
    fn collapsed_metadata_section_does_not_construct_metadata_lines() {
        use crate::detail_settings::{SectionKind, SectionState};
        let mut app = App::new();
        let pane = app.win.layout.focus();
        let palette = app.theme.palette();
        app.detail_settings
            .set_section(SectionKind::Metadata, SectionState::Fold);
        let mut lines = vec![Line::raw("body")];
        let mut sections = Vec::new();
        append_metadata_section(&mut lines, &mut sections, &app, pane, &palette, || {
            panic!("collapsed metadata section constructed its body lines")
        });
        assert_eq!(sections.len(), 1);
        assert!(sections[0].collapsed);
        assert!(lines
            .iter()
            .any(|line| line.to_string().contains("▸ Metadata")));

        app.detail_settings
            .set_section(SectionKind::Metadata, SectionState::Open);
        let mut lines = Vec::new();
        let mut sections = Vec::new();
        append_metadata_section(&mut lines, &mut sections, &app, pane, &palette, || {
            vec![Line::raw("Metadata"), Line::raw("Response ID")]
        });
        assert_eq!(
            lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>(),
            vec!["▾ Metadata".to_owned(), "Response ID".to_owned()]
        );
        assert_eq!(sections.len(), 1);
        assert!(!sections[0].collapsed);
    }
    #[test]
    fn cached_detail_paint_matches_paragraph_wrapping_and_highlights() {
        use crate::execution::{
            DetailDocument, DetailDocumentKey, DocHighlights, HighlightInterval, LineMap,
        };
        use crate::selection::DetailDocKey;
        use ratatui::widgets::Widget;

        let app = App::new();
        let palette = app.theme.palette();
        let bg = palette.surface;
        let red = Style::new().fg(Color::Red);
        let blue = Style::new().fg(Color::Blue);
        let lines = vec![
            Line::raw(""),
            Line::from(vec![
                Span::raw("alpha "),
                Span::styled("beta gamma", red),
                Span::raw(" delta"),
            ]),
            Line::raw("wide 界界 emoji 👩‍💻 end with trailing spaces   "),
            Line::raw("  indented words that wrap at several widths with whitespace"),
            Line::from(vec![Span::raw("short"), Span::styled(" line", blue)]),
        ];
        let mut maps = synthetic_maps(lines.len());
        maps[1] = LineMap {
            block: 0,
            source: (0..lines[1].width()).map(Some).collect(),
        };
        let mut highlights = DocHighlights::default();
        highlights.insert(
            0,
            HighlightInterval {
                start: 7,
                end: 15,
                current: true,
            },
        );
        let session = app.ws.default_id_for_test();
        for width in 1..=24u16 {
            let key = DetailDocumentKey {
                selection: DetailDocKey {
                    session,
                    revision: 0,
                    flow: false,
                    width,
                    target: None,
                    settings: app.detail_settings.clone(),
                    metadata: false,
                    expansion: Default::default(),
                    reveals: Default::default(),
                    auto_reveal_current: false,
                },
                context: false,
                palette,
                focused: None,
                reveal: None,
                live_seconds: None,
                event_index: 0,
            };
            let doc = std::sync::Arc::new(DetailDocument::new(
                key,
                lines.clone(),
                maps.clone(),
                Vec::new(),
                false,
                Vec::new(),
            ));
            let mut cache = crate::execution::DetailCache::default();
            cache.install_document(doc.clone());
            let layout = cache.layout(&doc, width);
            let expected_count = Paragraph::new(lines.clone())
                .wrap(Wrap { trim: false })
                .line_count(width);
            assert_eq!(
                layout.content_rows, expected_count,
                "layout count differs at width {width}"
            );
            let height = 7u16;
            let area = Rect::new(0, 0, width, height);
            let total = layout.content_rows;
            for scroll in 0..=total + 2 {
                let mut expected = Buffer::empty(area);
                Paragraph::new(lines.clone())
                    .wrap(Wrap { trim: false })
                    .style(Style::new().bg(bg))
                    .scroll((scroll.min(total) as u16, 0))
                    .render(area, &mut expected);
                let mut actual = Buffer::empty(area);
                let no_highlights = DocHighlights::default();
                paint_detail_document(
                    &mut actual,
                    area,
                    bg,
                    &doc,
                    &layout,
                    scroll.min(total),
                    (&no_highlights, Style::default(), Style::default()),
                );
                assert_eq!(
                    actual, expected,
                    "plain paint differs at width {width} scroll {scroll}"
                );

                let mut highlighted_lines = lines.clone();
                crate::execution::apply_line_highlights(
                    &mut highlighted_lines,
                    &maps,
                    &highlights,
                    Style::new()
                        .fg(palette.background)
                        .bg(palette.accent)
                        .bold(),
                    Style::new()
                        .fg(palette.accent)
                        .bg(palette.raised)
                        .underlined(),
                );
                let mut expected = Buffer::empty(area);
                Paragraph::new(highlighted_lines)
                    .wrap(Wrap { trim: false })
                    .style(Style::new().bg(bg))
                    .scroll((scroll.min(total) as u16, 0))
                    .render(area, &mut expected);
                let mut actual = Buffer::empty(area);
                paint_detail_document(
                    &mut actual,
                    area,
                    bg,
                    &doc,
                    &layout,
                    scroll.min(total),
                    (
                        &highlights,
                        Style::new()
                            .fg(palette.background)
                            .bg(palette.accent)
                            .bold(),
                        Style::new()
                            .fg(palette.accent)
                            .bg(palette.raised)
                            .underlined(),
                    ),
                );
                assert_eq!(
                    actual, expected,
                    "highlight paint differs at width {width} scroll {scroll}"
                );
            }
        }
    }

    #[test]
    fn border_styles_select_glyphs_and_color_overrides() {
        use crate::appearance::BorderStyle;

        let mut app = App::new();
        app.apply_built_in_layout(1);
        app.border_style = BorderStyle::Vintage;
        app.border_focused_color = None;
        app.border_unfocused_color = None;
        let palette = app.theme.palette();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();

        let corners = |app: &mut App,
                       terminal: &mut Terminal<TestBackend>|
         -> (char, char, Color, Color) {
            terminal.draw(|frame| draw(frame, app)).unwrap();
            let focused_id = app.win.layout.focus();
            let panes = app.hits.pane_rects.clone();
            assert_eq!(panes.len(), 2, "expected a split workspace");
            let focused = panes.iter().find(|(id, _)| *id == focused_id).unwrap().1;
            let unfocused = panes.iter().find(|(id, _)| *id != focused_id).unwrap().1;
            let buffer = terminal.backend().buffer();
            let corner =
                |rect: Rect| -> char { buffer[(rect.x, rect.y)].symbol().chars().next().unwrap() };
            (
                corner(focused),
                corner(unfocused),
                buffer[(focused.x, focused.y)].fg,
                buffer[(unfocused.x, unfocused.y)].fg,
            )
        };

        let (focused_corner, unfocused_corner, focused_fg, unfocused_fg) =
            corners(&mut app, &mut terminal);
        assert_eq!(focused_corner, '╭');
        assert_eq!(unfocused_corner, '╭');
        assert_eq!(focused_fg, palette.border);
        assert_eq!(unfocused_fg, palette.raised);
        assert_ne!(focused_fg, unfocused_fg);

        let focused_color = Color::Rgb(1, 2, 3);
        let unfocused_color = Color::Rgb(4, 5, 6);
        app.border_focused_color = Some(focused_color);
        app.border_unfocused_color = Some(unfocused_color);
        let (_, _, focused_fg, unfocused_fg) = corners(&mut app, &mut terminal);
        assert_eq!(focused_fg, focused_color);
        assert_eq!(unfocused_fg, unfocused_color);

        app.border_style = BorderStyle::Modern;
        app.border_focused_color = None;
        app.border_unfocused_color = None;
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let focused_id = app.win.layout.focus();
        let panes = app.hits.pane_rects.clone();
        let focused = panes.iter().find(|(id, _)| *id == focused_id).unwrap().1;
        let unfocused = panes.iter().find(|(id, _)| *id != focused_id).unwrap().1;
        let buffer = terminal.backend().buffer();
        assert_ne!(buffer[(focused.x, focused.y)].symbol(), "┌");
        assert_ne!(buffer[(focused.x, focused.y)].symbol(), "╭");
        assert_ne!(buffer[(unfocused.x, unfocused.y)].symbol(), "┌");
        assert_ne!(buffer[(unfocused.x, unfocused.y)].symbol(), "╭");
        let divider = app.hits.dividers[0].line;
        let (sx, sy) = (divider.x, divider.y + divider.height / 2);
        assert_eq!(
            buffer[(sx, sy)].symbol(),
            if app.hits.dividers[0].dir == crate::bsp::Dir::Horizontal {
                "│"
            } else {
                "─"
            }
        );
        assert_eq!(buffer[(sx, sy)].fg, palette.border);

        app.border_focused_color = Some(focused_color);
        app.border_unfocused_color = Some(unfocused_color);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(sx, sy)].fg, focused_color);

        app.border_style = BorderStyle::Vintage;
        app.border_focused_color = None;
        app.border_unfocused_color = None;
        app.session_colors.background = crate::appearance::ColorChoice::White;
        let wall = app.win.layout.focus();
        let detail = app
            .hits
            .pane_rects
            .iter()
            .find(|(id, _)| *id != wall)
            .unwrap()
            .0;
        let (_, _, focused_fg, _) = corners(&mut app, &mut terminal);
        assert_eq!(focused_fg, Color::Rgb(40, 46, 62));
        app.win.layout.set_focus(detail);
        let (_, _, focused_fg, unfocused_fg) = corners(&mut app, &mut terminal);
        assert_eq!(focused_fg, palette.border);
        assert_eq!(unfocused_fg, Color::Rgb(112, 119, 134));
        app.border_focused_color = Some(focused_color);
        app.border_unfocused_color = Some(unfocused_color);
        let (_, _, focused_fg, unfocused_fg) = corners(&mut app, &mut terminal);
        assert_eq!(focused_fg, focused_color);
        assert_eq!(unfocused_fg, unfocused_color);
    }

    #[test]
    fn modern_separators_use_junctions_and_focused_perimeter_color() {
        use crate::appearance::BorderStyle;
        use crate::bsp::Dir;

        let mut app = App::new();
        app.split_focused_layout(Dir::Horizontal, 0.5).unwrap();
        app.split_focused_layout(Dir::Vertical, 0.5).unwrap();
        let wall = 0;
        app.win.layout.set_focus(wall);
        app.split_focused_layout(Dir::Vertical, 0.5).unwrap();
        app.win.layout.set_focus(wall);
        app.border_style = BorderStyle::Modern;
        app.border_focused_color = None;
        app.border_unfocused_color = None;
        let palette = app.theme.palette();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let panes = app.hits.pane_rects.clone();
        assert_eq!(panes.len(), 4);
        let focused = panes.iter().find(|(id, _)| *id == wall).unwrap().1;
        let junction = (focused.right(), focused.bottom());
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[junction].symbol(), "┼");
        assert_eq!(buffer[junction].fg, palette.border);
        assert_eq!(buffer[(focused.right(), focused.y)].symbol(), "│");
        assert_eq!(buffer[(focused.right(), focused.y)].fg, palette.border);
        assert_eq!(buffer[(focused.x, focused.bottom())].symbol(), "─");
        assert_eq!(buffer[(focused.x, focused.bottom())].fg, palette.border);
        let below = (focused.right(), focused.bottom() + 1);
        assert_eq!(buffer[below].symbol(), "│");
        assert_eq!(buffer[below].fg, palette.raised);
        let right = (focused.right() + 1, focused.bottom());
        assert_eq!(buffer[right].symbol(), "─");
        assert_eq!(buffer[right].fg, palette.raised);

        let focused_color = Color::Rgb(1, 2, 3);
        let unfocused_color = Color::Rgb(4, 5, 6);
        app.border_focused_color = Some(focused_color);
        app.border_unfocused_color = Some(unfocused_color);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[junction].fg, focused_color);
        assert_eq!(buffer[(focused.right(), focused.y)].fg, focused_color);
        assert_eq!(buffer[(focused.x, focused.bottom())].fg, focused_color);
        assert_eq!(buffer[below].fg, unfocused_color);
        assert_eq!(buffer[right].fg, unfocused_color);
    }

    #[test]
    fn modern_pane_expands_without_box_and_zoom_badge_overlays_tab_row() {
        use crate::appearance::BorderStyle;

        let mut app = App::new();
        app.border_style = BorderStyle::Modern;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let pane = app.hits.pane_rects[0].1;
        let body = app.hits.bodies[0].2;
        assert_eq!(
            body,
            Rect::new(pane.x, pane.y + 1, pane.width, pane.height - 1)
        );
        assert!(app.hits.dividers.is_empty());
        for (_, _, rect) in &app.hits.tabs {
            assert_eq!(rect.y, pane.y);
        }
        for (_, rect) in &app.hits.add_session_tabs {
            assert_eq!(rect.y, pane.y);
        }

        app.apply_built_in_layout(1);
        app.toggle_zoom();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let tree = app.hits.tree.unwrap().0;
        let pane = app.hits.pane_rects[0].1;
        assert_eq!(
            pane,
            Rect::new(tree.x + 1, tree.y + 1, tree.width - 2, tree.height - 2)
        );
        assert!(app.hits.dividers.is_empty());
        let row: String = (pane.x..pane.right())
            .map(|x| terminal.backend().buffer()[(x, pane.y)].symbol())
            .collect();
        assert!(row.contains(" ZOOM "), "{row}");
        assert!(app.hits.tabs.iter().any(|(_, _, rect)| rect.y == pane.y));
        assert_eq!(terminal.backend().buffer()[(tree.x, tree.y)].symbol(), "┌");
    }

    #[test]
    fn modern_workspace_frame_shows_focused_segments_and_tees() {
        use crate::appearance::BorderStyle;
        use crate::bsp::Dir;

        let mut app = App::new();
        app.border_style = BorderStyle::Modern;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let tree = app.hits.tree.unwrap().0;
        let pane = app.hits.pane_rects[0].1;
        assert_eq!(
            pane,
            Rect::new(tree.x + 1, tree.y + 1, tree.width - 2, tree.height - 2)
        );
        assert!(app.hits.dividers.is_empty());
        let default_focused = Color::Rgb(0x6c, 0xb4, 0xee);
        let buffer = terminal.backend().buffer();
        for (point, glyph) in [
            ((tree.x, tree.y), "┌"),
            ((tree.right() - 1, tree.y), "┐"),
            ((tree.x, tree.bottom() - 1), "└"),
            ((tree.right() - 1, tree.bottom() - 1), "┘"),
            ((tree.x + tree.width / 2, tree.y), "─"),
            ((tree.x, tree.y + tree.height / 2), "│"),
        ] {
            assert_eq!(buffer[point].symbol(), glyph, "{point:?}");
            assert_eq!(buffer[point].fg, default_focused, "{point:?}");
        }

        let focused_color = Color::Rgb(1, 2, 3);
        let unfocused_color = Color::Rgb(4, 5, 6);
        app.border_focused_color = Some(focused_color);
        app.border_unfocused_color = Some(unfocused_color);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(tree.x, tree.y)].fg, focused_color);

        let mut app = App::new();
        app.split_focused_layout(Dir::Horizontal, 0.5).unwrap();
        app.split_focused_layout(Dir::Vertical, 0.5).unwrap();
        let wall = 0;
        app.win.layout.set_focus(wall);
        app.split_focused_layout(Dir::Vertical, 0.5).unwrap();
        app.win.layout.set_focus(wall);
        app.border_style = BorderStyle::Modern;
        app.border_focused_color = Some(focused_color);
        app.border_unfocused_color = Some(unfocused_color);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let tree = app.hits.tree.unwrap().0;
        let panes = app.hits.pane_rects.clone();
        let focused = panes.iter().find(|(id, _)| *id == wall).unwrap().1;
        let other = panes
            .iter()
            .find(|(id, rect)| *id != wall && rect.y == focused.y && rect.x > focused.x)
            .unwrap()
            .1;
        let buffer = terminal.backend().buffer();
        let top_tee = (focused.right(), tree.y);
        assert_eq!(buffer[top_tee].symbol(), "┬");
        assert_eq!(buffer[top_tee].fg, focused_color);
        let left_tee = (tree.x, focused.bottom());
        assert_eq!(buffer[left_tee].symbol(), "├");
        assert_eq!(buffer[left_tee].fg, focused_color);
        let right_tee = (tree.right() - 1, focused.bottom());
        assert_eq!(buffer[right_tee].symbol(), "┤");
        assert_eq!(buffer[right_tee].fg, unfocused_color);
        let bottom_tee = (focused.right(), tree.bottom() - 1);
        assert_eq!(buffer[bottom_tee].symbol(), "┴");
        assert_eq!(buffer[bottom_tee].fg, unfocused_color);
        let top_right = (other.x + 1, tree.y);
        assert_eq!(buffer[top_right].symbol(), "─");
        assert_eq!(buffer[top_right].fg, unfocused_color);
    }

    #[test]
    fn modern_frame_clips_overshooting_segments_to_workspace() {
        use crate::appearance::BorderStyle;
        use crate::bsp::{Dir, Divider};

        let app = App::new();
        assert_eq!(app.border_style, BorderStyle::Modern);
        let palette = app.theme.palette();
        let outer = Rect::new(4, 3, 20, 8);
        let dividers = [
            Divider {
                split: 1,
                dir: Dir::Horizontal,
                line: Rect::new(0, outer.y, 40, 1),
                parent: outer,
                ratio: 0.5,
            },
            Divider {
                split: 2,
                dir: Dir::Horizontal,
                line: Rect::new(0, outer.y + 4, 40, 1),
                parent: outer,
                ratio: 0.5,
            },
            Divider {
                split: 3,
                dir: Dir::Vertical,
                line: Rect::new(outer.x + 5, 0, 1, 16),
                parent: outer,
                ratio: 0.5,
            },
        ];
        let mut terminal = Terminal::new(TestBackend::new(40, 16)).unwrap();
        terminal
            .draw(|frame| {
                draw_modern_borders(frame, &app, outer, &[], &dividers, &palette);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        for (point, glyph) in [
            ((outer.x, outer.y), "┌"),
            ((outer.right() - 1, outer.y), "┐"),
            ((outer.x, outer.bottom() - 1), "└"),
            ((outer.right() - 1, outer.bottom() - 1), "┘"),
            ((outer.x, outer.y + 4), "├"),
            ((outer.right() - 1, outer.y + 4), "┤"),
            ((outer.x + 5, outer.y), "┬"),
            ((outer.x + 5, outer.bottom() - 1), "┴"),
        ] {
            assert_eq!(buffer[point].symbol(), glyph, "{point:?}");
        }
        for y in [outer.y, outer.y + 4] {
            for x in (0..outer.x).chain(outer.right()..40) {
                assert_eq!(buffer[(x, y)].symbol(), " ", "({x},{y})");
            }
        }
        for y in (0..outer.y).chain(outer.bottom()..16) {
            assert_eq!(buffer[(outer.x + 5, y)].symbol(), " ", "(x,{y})");
        }
    }

    #[test]
    fn theme_settings_edit_border_colors_and_reject_invalid_hex() {
        use crossterm::event::KeyEvent;

        let mut app = App::new();
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let press = |app: &mut App, code| {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE), 24);
        };
        let type_text = |app: &mut App, text: &str| {
            for character in text.chars() {
                app.handle_key(
                    KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
                    24,
                );
            }
        };
        press(&mut app, KeyCode::F(12));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.settings_page, SettingsPage::Theme);
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains("Focused border color"), "{screen}");
        assert!(screen.contains("Unfocused border color"), "{screen}");

        press(&mut app, KeyCode::Char('3'));
        app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL), 24);
        type_text(&mut app, "#112233");
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("#112233"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.border_focused_color, Some(Color::Rgb(0x11, 0x22, 0x33)));
        assert!(app.border_color_edit.is_none());
        assert!(app
            .appearance_preferences()
            .contains("border_focused_color=#112233\n"));

        press(&mut app, KeyCode::Char('3'));
        app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL), 24);
        type_text(&mut app, "not-a-color");
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.border_focused_color, Some(Color::Rgb(0x11, 0x22, 0x33)));
        assert!(app.border_color_edit.is_some());
        assert!(app
            .appearance_preferences()
            .contains("border_focused_color=#112233\n"));
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        assert!(terminal.backend().to_string().contains("Use #rrggbb"));
        press(&mut app, KeyCode::Esc);
        assert!(app.border_color_edit.is_none());
        assert!(app.settings_open);
        assert_eq!(app.border_focused_color, Some(Color::Rgb(0x11, 0x22, 0x33)));

        press(&mut app, KeyCode::Char('4'));
        app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL), 24);
        type_text(&mut app, "#aAbBcC");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.border_unfocused_color,
            Some(Color::Rgb(0xaa, 0xbb, 0xcc))
        );
        let prefs = app.appearance_preferences();
        assert!(prefs.contains("border_focused_color=#112233\n"), "{prefs}");
        assert!(
            prefs.contains("border_unfocused_color=#aabbcc\n"),
            "{prefs}"
        );
        let mut restored = App::new();
        restored.restore_appearance(&prefs);
        assert_eq!(restored.border_focused_color, app.border_focused_color);
        assert_eq!(restored.border_unfocused_color, app.border_unfocused_color);
    }
}
