//! Opt-in physical wheel diagnostics.
//!
//! Enabled only when `GEVH_WHEEL_LOG` names a writable file. Every vertical wheel event then
//! appends one JSON line to that file: the raw Crossterm coordinates, the outer terminal size,
//! the last rendered frame and the resolved pane/content rectangles, the pane-relative
//! coordinates, the child's PTY and emulator sizes, its negotiated mouse modes, the chosen
//! routing policy, the exact bytes written to the child, and the host scroll offset before and
//! after. Nothing is rendered on screen and no keyboard input is read or logged.
//!
//! The first line is a header describing the frame, so a log can be interpreted on its own.

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::app::pane::Kind;
use crate::app::HitRects;
use crate::bsp::PaneId;
use crate::pty::MouseTrace;

/// True when `GEVH_WHEEL_LOG` names a non-empty path.
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED
        .get_or_init(|| std::env::var_os("GEVH_WHEEL_LOG").is_some_and(|value| !value.is_empty()))
}

struct Sink {
    file: std::fs::File,
    started: Instant,
    seq: u64,
    header: bool,
}

fn sink() -> Option<&'static Mutex<Sink>> {
    static SINK: OnceLock<Option<Mutex<Sink>>> = OnceLock::new();
    SINK.get_or_init(|| {
        let path = std::env::var_os("GEVH_WHEEL_LOG")?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        Some(Mutex::new(Sink {
            file,
            started: Instant::now(),
            seq: 0,
            header: false,
        }))
    })
    .as_ref()
}

/// One wheel event captured before routing. Complete it by emitting it after dispatch.
pub(crate) struct Pending {
    seq: u64,
    unix_ms: u128,
    elapsed_ms: u128,
    dir: &'static str,
    modifiers: String,
    raw: (u16, u16),
    term: Option<(u16, u16)>,
    pixels: Option<(u16, u16)>,
    frame: Option<Rect>,
    tree: Option<(Rect, [bool; 4])>,
    viewport_h: u16,
    focus: PaneId,
    bodies: Vec<(PaneId, Kind, Rect)>,
    target: Option<(PaneId, Kind, Rect)>,
    content: Option<Rect>,
    dispatched: bool,
    view_before: Option<(u16, u16, bool)>,
    view_after: Option<(u16, u16, bool)>,
}

impl Pending {
    pub(crate) fn shell(&self) -> Option<crate::app::ShellId> {
        match self.target {
            Some((_, Kind::Shell(shell), _)) => Some(shell),
            _ => None,
        }
    }

    pub(crate) fn target(&self) -> Option<(PaneId, Kind, Rect)> {
        self.target
    }

    /// The pane's own viewport before and after routing: (scroll, max, follow).
    pub(crate) fn set_view(
        &mut self,
        before: Option<(u16, u16, bool)>,
        after: Option<(u16, u16, bool)>,
    ) {
        self.view_before = before;
        self.view_after = after;
    }
}

/// Records the event's raw coordinates and the geometry it will be resolved against.
pub(crate) fn begin(
    m: &MouseEvent,
    hits: &HitRects,
    frame: Option<Rect>,
    viewport_h: u16,
    focus: PaneId,
) -> Option<Pending> {
    if !enabled() {
        return None;
    }
    build(m, hits, frame, viewport_h, focus)
}

/// The same record without the environment gate, so the resolution can be unit-tested.
fn build(
    m: &MouseEvent,
    hits: &HitRects,
    frame: Option<Rect>,
    viewport_h: u16,
    focus: PaneId,
) -> Option<Pending> {
    let dir = match m.kind {
        MouseEventKind::ScrollUp => "up",
        MouseEventKind::ScrollDown => "down",
        _ => return None,
    };
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let (seq, elapsed_ms) = sink()
        .and_then(|sink| {
            sink.lock().ok().map(|mut sink| {
                sink.seq += 1;
                (sink.seq, sink.started.elapsed().as_millis())
            })
        })
        .unwrap_or_default();
    let point = (m.column, m.row).into();
    let target = hits
        .bodies
        .iter()
        .copied()
        .find(|&(_, _, rect)| rect.contains(point));
    let content = target.and_then(|(pane, kind, _)| {
        hits.text_areas
            .iter()
            .find(|area| area.pane == pane && area.kind == kind && area.rect.contains(point))
            .map(|area| area.rect)
    });
    Some(Pending {
        seq,
        unix_ms,
        elapsed_ms,
        dir,
        modifiers: format!("{:?}", m.modifiers),
        raw: (m.column, m.row),
        term: crossterm::terminal::size().ok(),
        pixels: crossterm::terminal::window_size()
            .ok()
            .map(|size| (size.width, size.height)),
        frame,
        tree: hits.tree,
        viewport_h,
        focus,
        bodies: hits.bodies.clone(),
        target,
        content,
        dispatched: false,
        view_before: None,
        view_after: None,
    })
}

/// Called by `App::handle_mouse` once the wheel has been routed.
pub(crate) fn arm(pending: &mut Option<Pending>) {
    if let Some(pending) = pending {
        pending.dispatched = true;
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Wall => "session",
        Kind::SessionTab(_) => "session-tab",
        Kind::Detail => "detail",
        Kind::Answer => "answer",
        Kind::System => "system",
        Kind::Shell(_) => "shell",
    }
}

fn rect_json(rect: Rect) -> String {
    format!("[{},{},{},{}]", rect.x, rect.y, rect.width, rect.height)
}

fn bytes_json(bytes: &[u8]) -> (String, String) {
    let mut text = String::new();
    for &byte in bytes {
        match byte {
            0x1b => text.push_str("ESC"),
            0x20..=0x7e => text.push(byte as char),
            _ => {
                let _ = write!(text, "\\x{byte:02x}");
            }
        }
    }
    let mut hex = String::new();
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    (text, hex)
}

fn pair_json(pair: Option<(u16, u16)>) -> String {
    pair.map_or("null".to_string(), |(a, b)| format!("[{a},{b}]"))
}

/// Writes the finished record. `trace` carries the child-side facts for the same event.
pub(crate) fn emit(pending: &Pending, trace: Option<&MouseTrace>) {
    let Some(sink) = sink() else { return };
    let Ok(mut sink) = sink.lock() else { return };
    if !sink.header {
        sink.header = true;
        let bodies: Vec<String> = pending
            .bodies
            .iter()
            .map(|(pane, kind, rect)| {
                format!("[{pane},\"{}\",{}]", kind_name(*kind), rect_json(*rect))
            })
            .collect();
        let _ = writeln!(
            sink.file,
            "{{\"kind\":\"start\",\"unix_ms\":{},\"elapsed_ms\":{},\"gevh\":\"{}\",\"term\":{},\"pixels\":{},\"frame\":{},\"tree\":{},\"viewport_h\":{},\"focus\":{},\"bodies\":[{}]}}",
            pending.unix_ms,
            pending.elapsed_ms,
            env!("CARGO_PKG_VERSION"),
            pair_json(pending.term),
            pair_json(pending.pixels),
            pending.frame.map_or("null".to_string(), rect_json),
            pending
                .tree
                .map_or("null".to_string(), |(rect, chrome)| format!(
                    "{{\"rect\":{},\"chrome\":[{},{},{},{}]}}",
                    rect_json(rect),
                    chrome[0],
                    chrome[1],
                    chrome[2],
                    chrome[3]
                )),
            pending.viewport_h,
            pending.focus,
            bodies.join(",")
        );
    }
    let target = pending
        .target
        .map(|(pane, kind, rect)| {
            format!(
                "{{\"pane\":{pane},\"kind\":\"{}\",\"body\":{}}}",
                kind_name(kind),
                rect_json(rect)
            )
        })
        .unwrap_or_else(|| "null".to_string());
    let content = pending.content.map_or("null".to_string(), rect_json);
    let relative = match (pending.content, pending.target) {
        (Some(rect), Some(_)) => format!(
            "[{},{}]",
            pending.raw.0.saturating_sub(rect.x),
            pending.raw.1.saturating_sub(rect.y)
        ),
        _ => "null".to_string(),
    };
    let view = match (pending.view_before, pending.view_after) {
        (Some(before), Some(after)) => format!(
            "{{\"before\":[{},{},{}],\"after\":[{},{},{}]}}",
            before.0, before.1, before.2, after.0, after.1, after.2
        ),
        _ => "null".to_string(),
    };
    let (pty, screen, history, offset, modes, policy, report) = match trace {
        Some(trace) => (
            format!("[{},{}]", trace.pty.0, trace.pty.1),
            format!("[{},{}]", trace.screen.0, trace.screen.1),
            trace.history.to_string(),
            format!("[{},{}]", trace.offset.0, trace.offset.1),
            format!(
                "{{\"tracking\":\"{}\",\"encoding\":\"{}\",\"alt\":{},\"alt_scroll\":{}}}",
                trace.tracking, trace.encoding, trace.alternate, trace.alternate_scroll
            ),
            trace.policy.to_string(),
            {
                let (text, hex) = bytes_json(&trace.report);
                format!("{{\"text\":\"{text}\",\"hex\":\"{hex}\"}}")
            },
        ),
        None => (
            "null".to_string(),
            "null".to_string(),
            "null".to_string(),
            "null".to_string(),
            "null".to_string(),
            if !pending.dispatched {
                "not-dispatched".to_string()
            } else {
                match pending.target.map(|(_, kind, _)| kind) {
                    Some(Kind::Wall | Kind::SessionTab(_)) => "session-wall".to_string(),
                    Some(Kind::Detail) => "detail-viewport".to_string(),
                    Some(Kind::Answer) => "answer-viewport".to_string(),
                    Some(Kind::System) => "ignored-system".to_string(),
                    Some(Kind::Shell(_)) => "shell-no-trace".to_string(),
                    None => "no-pane".to_string(),
                }
            },
            "null".to_string(),
        ),
    };
    let _ = writeln!(
        sink.file,
        "{{\"kind\":\"wheel\",\"seq\":{},\"unix_ms\":{},\"elapsed_ms\":{},\"dir\":\"{}\",\"mods\":\"{}\",\"raw\":[{},{}],\"term\":{},\"pixels\":{},\"frame\":{},\"viewport_h\":{},\"target\":{},\"content\":{},\"relative\":{},\"pty\":{},\"screen\":{},\"history\":{},\"host\":{},\"modes\":{},\"policy\":\"{}\",\"report\":{},\"view\":{}}}",
        pending.seq,
        pending.unix_ms,
        pending.elapsed_ms,
        pending.dir,
        pending.modifiers,
        pending.raw.0,
        pending.raw.1,
        pair_json(pending.term),
        pair_json(pending.pixels),
        pending.frame.map_or("null".to_string(), rect_json),
        pending.viewport_h,
        target,
        content,
        relative,
        pty,
        screen,
        history,
        offset,
        modes,
        policy,
        report,
        view
    );
    let _ = sink.file.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseEvent};

    fn wheel(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// The diagnostic must resolve exactly what the router resolves: the pane body under the
    /// raw cell, and the content rectangle only when the cell is inside it.
    #[test]
    fn resolves_pane_body_and_content_without_rendering() {
        let body = Rect::new(1, 3, 138, 34);
        let content = Rect::new(1, 3, 137, 34);
        let mut hits = HitRects::default();
        hits.bodies.push((0, Kind::Wall, body));
        hits.text_areas.push(crate::selection::TextArea {
            pane: 0,
            kind: Kind::Wall,
            rect: content,
            gutter: None,
        });
        hits.tree = Some((Rect::new(0, 1, 140, 36), [true, false, false, true]));

        let inside = build(&wheel(10, 10), &hits, Some(Rect::new(0, 0, 140, 38)), 8, 0).unwrap();
        assert_eq!(inside.target, Some((0, Kind::Wall, body)));
        assert_eq!(inside.content, Some(content));
        assert_eq!(inside.raw, (10, 10));
        assert!(!inside.dispatched);

        // The reserved right column of a shell pane is body but not content.
        let gutter = build(&wheel(138, 10), &hits, None, 8, 0).unwrap();
        assert_eq!(gutter.target, Some((0, Kind::Wall, body)));
        assert_eq!(gutter.content, None);

        assert_eq!(
            build(&wheel(139, 10), &hits, None, 8, 0).unwrap().target,
            None
        );
        assert_eq!(build(&wheel(1, 2), &hits, None, 8, 0).unwrap().target, None);
    }

    #[test]
    fn ignores_events_that_are_not_wheels() {
        let mut hits = HitRects::default();
        hits.bodies.push((0, Kind::Wall, Rect::new(0, 0, 10, 10)));
        for kind in [
            MouseEventKind::Down(crossterm::event::MouseButton::Left),
            MouseEventKind::Up(crossterm::event::MouseButton::Left),
            MouseEventKind::Moved,
        ] {
            let event = MouseEvent {
                kind,
                column: 1,
                row: 1,
                modifiers: KeyModifiers::NONE,
            };
            assert!(build(&event, &hits, None, 8, 0).is_none());
        }
        assert!(build(&wheel(1, 1), &hits, None, 8, 0).is_some());
    }

    #[test]
    fn renders_report_bytes_as_text_and_hex() {
        let (text, hex) = bytes_json(b"\x1b[<64;9;9M");
        assert_eq!(text, "ESC[<64;9;9M");
        assert_eq!(hex, "1b5b3c36343b393b394d");
    }
}
