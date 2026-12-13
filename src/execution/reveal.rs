//! Clip freshly formatted content only. No text buffers survive a frame.
use crate::session::playback::Playback;
use ratatui::text::Line;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Reveal<'a> {
    pub player: &'a Playback,
    pub rate: u32,
    pub pending: bool,
    pub activity: &'a crate::session::Activity,
}

#[derive(Clone, Copy)]
pub(super) enum Unit {
    Text,
    Output,
    Lines,
}

impl Reveal<'_> {
    pub fn apply(
        &mut self,
        lines: &mut Vec<Line<'static>>,
        start: usize,
        record: usize,
        unit: Unit,
    ) {
        let Some(age) = self.player.age(record) else {
            return;
        };
        if age >= Duration::from_secs(6) || start == lines.len() {
            return;
        }
        if matches!(unit, Unit::Lines) {
            let end = start + 1 + (age.as_millis() / 65) as usize;
            self.pending |= end < lines.len();
            lines.truncate(end);
            return;
        }
        let seconds = age.as_secs_f64();
        let count = match unit {
            Unit::Text => {
                // Only timing carried by this observation may pace its text.
                // Later accounting must never rewind an older reveal.
                let generation = self
                    .activity
                    .records
                    .iter()
                    .find(|r| r.line == record)
                    .and_then(|r| {
                        let first = r.native.get("time_to_first_token_ms")?.as_u64()?;
                        let ms = r.duration_ms?.checked_sub(first)?;
                        (ms > 0).then(|| Duration::from_millis(ms))
                    });
                if let Some(span) = generation {
                    if age >= span {
                        return;
                    }
                    let total: usize = lines[start..]
                        .iter()
                        .map(|l| l.to_string().graphemes(true).count())
                        .sum();
                    1 + (seconds / span.as_secs_f64() * total as f64) as usize
                } else {
                    1 + (seconds * f64::from(self.rate)) as usize
                }
            }
            Unit::Output => 16 * (1 + (age.as_millis() / 45) as usize),
            Unit::Lines => unreachable!(),
        };
        self.pending |= clip(lines, start, count);
    }
}

// Measure across span boundaries (even a combining mark can have a different
// style), then translate the grapheme boundary back to a UTF-8 span offset.
fn clip(lines: &mut Vec<Line<'static>>, start: usize, mut budget: usize) -> bool {
    for (index, line) in lines.iter_mut().enumerate().skip(start) {
        let text = line.to_string();
        let Some((mut cut, _)) = text.grapheme_indices(true).find(|_| {
            if budget == 0 {
                return true;
            }
            budget -= 1;
            false
        }) else {
            continue;
        };
        if cut == 0 {
            lines.truncate(index);
            return true;
        }
        for (i, span) in line.spans.iter_mut().enumerate() {
            if cut <= span.content.len() {
                span.content.to_mut().truncate(cut);
                line.spans.truncate(i + 1);
                break;
            }
            cut -= span.content.len();
        }
        lines.truncate(index + 1);
        return true;
    }
    false
}

#[test]
fn clipping_preserves_styles_and_whole_clusters_even_across_spans() {
    use ratatui::{
        style::{Color, Style},
        text::Span,
    };
    let style = Style::new().fg(Color::Red);
    let mut lines = vec![
        Line::from("Header"),
        Line::from(vec![Span::raw("e"), Span::styled("\u{301}👩‍💻🇫🇷終", style)]),
        Line::from("Next"),
    ];
    assert!(clip(&mut lines, 1, 3));
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].to_string(), "e\u{301}👩‍💻🇫🇷");
    assert_eq!(lines[1].spans[1].style, style);
    assert!(clip(&mut lines, 1, 1));
    assert_eq!(lines[1].to_string(), "e\u{301}");
    assert!(!clip(&mut lines, 1, 1));
}
