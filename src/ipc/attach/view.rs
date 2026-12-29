use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use crossterm::cursor::Show;
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::{backend::CrosstermBackend, layout::Rect, style::Color, Frame, Terminal};

use super::{
    AttachConnection, AttachEnd, AttachMessage, AttachScreen, AttachUpdate, WireError,
    WireErrorCode,
};
use crate::host_input::HostInput;
use crate::ipc::cli::events_interrupt;
use crate::ipc::ClientError;

pub(in crate::ipc) const INPUT_POLL_INTERVAL: Duration = Duration::from_millis(16);
pub(in crate::ipc) const CLOSE_WAIT: Duration = Duration::from_millis(600);

pub(in crate::ipc) struct HostTerminal {
    pub input: Option<HostInput>,
}

impl HostTerminal {
    pub fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let mut host = Self { input: None };
        crossterm::execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
        host.input = Some(HostInput::new()?);
        host.input.as_mut().unwrap().enable_mouse_capture()?;
        Ok(host)
    }
}

impl Drop for HostTerminal {
    fn drop(&mut self) {
        // End bracketed paste while the attach screen is active, before
        // waiting for the Windows console reader to stop.
        let _ = crossterm::execute!(io::stdout(), DisableBracketedPaste);
        if let Some(mut input) = self.input.take() {
            let _ = input.disable_mouse_capture();
            // Windows HostInput restores the mode it saw at construction.
            drop(input);
        }
        let _ = crossterm::execute!(io::stdout(), LeaveAlternateScreen);
        let _ = crossterm::execute!(io::stdout(), Show);
        let _ = terminal::disable_raw_mode();
    }
}

pub(in crate::ipc) fn run(
    connection: &mut AttachConnection,
    err: &mut impl Write,
) -> Result<Option<AttachEnd>, ClientError> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other("attach requires an interactive terminal").into());
    }
    writeln!(err, "Attached to {} · Ctrl+] to detach", connection.title())?;
    err.flush()?;
    events_interrupt::install();
    let outcome = {
        let mut host = HostTerminal::enter()?;
        let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        drive(connection, &mut terminal, host.input.as_mut().unwrap())
    };
    let outcome = if events_interrupt::requested() {
        None
    } else {
        outcome?
    };
    if outcome.is_none() {
        // Restore the screen before waiting for the server to consume Detach.
        // A simultaneous terminal exit or server stop can close this stream.
        let _ = connection.send(AttachMessage::Detach);
        let _ = connection.wait_for_end(CLOSE_WAIT);
    }
    Ok(outcome)
}

fn drive(
    connection: &mut AttachConnection,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    input: &mut HostInput,
) -> Result<Option<AttachEnd>, ClientError> {
    let size = terminal.size()?;
    let mut sent = connection.send(AttachMessage::Resize {
        cols: size.width,
        rows: size.height,
    });
    let mut screen = None;
    let mut displayed = Rect::ZERO;
    let mut redraw = true;
    loop {
        if events_interrupt::requested() {
            return Ok(None);
        }
        let update = match sent {
            Ok(()) => connection.take_update(),
            Err(ClientError::Io(error)) => {
                // The peer may close the write direction just after sending
                // its lifecycle message. Let the reader surface that result.
                let update = connection.wait_for_end(CLOSE_WAIT);
                if update.end.is_none() {
                    return Err(error.into());
                }
                update
            }
            Err(error) => return Err(error),
        };
        let AttachUpdate { screen: next, end } = update;
        if let Some(next) = next {
            screen = Some(next);
            redraw = true;
        }
        if redraw {
            terminal.draw(|frame| displayed = draw(frame, screen.as_ref()))?;
            redraw = false;
        }
        if let Some(end) = end {
            return Ok(Some(end));
        }

        sent = Ok(());
        let ready = input.poll(INPUT_POLL_INTERVAL)?;
        if let Some(notice) = input.take_notice() {
            return Err(ClientError::Protocol(WireError::new(
                WireErrorCode::InputRejected,
                notice,
            )));
        }
        if ready {
            match host_message(input.read()?, displayed, screen.as_ref()) {
                Some(AttachMessage::Detach) => return Ok(None),
                Some(message) => {
                    redraw = matches!(message, AttachMessage::Resize { .. });
                    sent = connection.send(message);
                }
                None => {}
            }
        }
    }
}

fn host_message(
    event: Event,
    displayed: Rect,
    screen: Option<&AttachScreen>,
) -> Option<AttachMessage> {
    match event {
        Event::Key(event) if event.kind != KeyEventKind::Release => Some(
            forwarded_key(event)
                .map_or(AttachMessage::Detach, |event| AttachMessage::Key { event }),
        ),
        Event::Mouse(mut event) if displayed.contains((event.column, event.row).into()) => {
            event.column -= displayed.x;
            event.row -= displayed.y;
            let cell = screen?
                .lines
                .get(usize::from(event.row))?
                .get(usize::from(event.column))?;
            if cell.wide && event.column + 1 >= displayed.width {
                return None;
            }
            Some(AttachMessage::Mouse { event })
        }
        Event::Paste(text) => Some(AttachMessage::Paste { text }),
        Event::Resize(cols, rows) => Some(AttachMessage::Resize { cols, rows }),
        _ => None,
    }
}

pub(in crate::ipc) fn forwarded_key(
    mut event: crossterm::event::KeyEvent,
) -> Option<crossterm::event::KeyEvent> {
    if event.modifiers == KeyModifiers::CONTROL {
        match event.code {
            // Unix and Windows VT decode raw 0x1d as Ctrl+5, 0x1c as Ctrl+4.
            KeyCode::Char(']' | '5' | '\u{1d}') => return None,
            KeyCode::Char('4' | '\u{1c}') => event.code = KeyCode::Char('\\'),
            _ => {}
        }
    }
    Some(event)
}

fn draw(frame: &mut Frame<'_>, screen: Option<&AttachScreen>) -> Rect {
    let Some(screen) = screen else {
        return Rect::ZERO;
    };
    let area = frame.area();
    let displayed = Rect::new(
        area.x,
        area.y,
        area.width.min(screen.cols),
        area.height.min(screen.rows),
    );
    crate::ui::draw_terminal_cells(frame, displayed, &screen.lines, Color::Reset);
    if let Some((col, row)) = screen.cursor {
        if col < displayed.width && row < displayed.height {
            frame.set_cursor_position((displayed.x + col, displayed.y + row));
        }
    }
    displayed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, MouseEvent, MouseEventKind};
    use ratatui::{backend::TestBackend, style::Modifier};

    #[test]
    fn attach_detach_chord_is_consumed_and_other_control_keys_forward() {
        let host_key = |c| {
            host_message(
                Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)),
                Rect::ZERO,
                None,
            )
        };
        for detach in [']', '5', '\u{1d}'] {
            assert!(matches!(host_key(detach), Some(AttachMessage::Detach)));
        }
        for (host, child) in [('c', 'c'), ('z', 'z'), ('\\', '\\'), ('4', '\\')] {
            assert!(matches!(
                host_key(host),
                Some(AttachMessage::Key { event })
                    if event.code == KeyCode::Char(child) && event.modifiers == KeyModifiers::CONTROL
            ));
        }
    }

    #[test]
    fn attach_stale_geometry_clips_or_pads_and_maps_only_displayed_cells() {
        let cell = |text: &str| crate::pty::ScreenCell {
            text: text.to_owned(),
            fg: Color::Indexed(42),
            bg: Some(Color::Rgb(1, 2, 3)),
            modifiers: Modifier::BOLD | Modifier::UNDERLINED,
            wide: false,
            wide_cont: false,
            selected: false,
        };
        let screen = AttachScreen {
            cols: 4,
            rows: 1,
            cursor: Some((3, 0)),
            lines: vec![vec![
                cell("a"),
                crate::pty::ScreenCell {
                    wide: true,
                    ..cell("界")
                },
                crate::pty::ScreenCell {
                    wide_cont: true,
                    ..cell(" ")
                },
                cell("z"),
            ]],
        };
        let mut terminal = Terminal::new(TestBackend::new(2, 1)).unwrap();
        let mut displayed = Rect::ZERO;
        terminal
            .draw(|frame| displayed = draw(frame, Some(&screen)))
            .unwrap();
        assert_eq!(displayed, Rect::new(0, 0, 2, 1));
        assert!(!terminal.backend().cursor_visible());
        assert_eq!(terminal.backend().buffer()[(1, 0)].symbol(), " ");
        let mouse = |column, row| {
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            })
        };
        assert!(host_message(mouse(1, 0), displayed, Some(&screen)).is_none());

        terminal.backend_mut().resize(6, 3);
        terminal
            .draw(|frame| displayed = draw(frame, Some(&screen)))
            .unwrap();
        assert_eq!(displayed, Rect::new(0, 0, 4, 1));
        assert!(terminal.backend().cursor_visible());
        terminal.backend_mut().assert_cursor_position((3, 0));
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(1, 0)].symbol(), "界");
        assert_eq!(buffer[(3, 0)].symbol(), "z");
        assert_eq!(buffer[(3, 0)].fg, Color::Indexed(42));
        assert_eq!(buffer[(3, 0)].bg, Color::Rgb(1, 2, 3));
        assert_eq!(
            buffer[(3, 0)].modifier,
            Modifier::BOLD | Modifier::UNDERLINED
        );
        assert_eq!(buffer[(4, 0)].symbol(), " ");
        assert_eq!(buffer[(0, 1)].symbol(), " ");

        assert!(host_message(mouse(4, 0), displayed, Some(&screen)).is_none());
        assert!(host_message(mouse(0, 1), displayed, Some(&screen)).is_none());
        assert!(matches!(
            host_message(mouse(3, 0), Rect::new(2, 0, 4, 1), Some(&screen)),
            Some(AttachMessage::Mouse { event }) if event.column == 1 && event.row == 0
        ));
    }
}
