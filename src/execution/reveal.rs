//! Clip freshly formatted content only. No text buffers survive a frame.
use crate::session::playback::Playback;
use crate::session::{Activity, Link, Session};
use ratatui::text::Line;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

/// Hard upper bound on one reveal group's animation, measured from the time
/// that group starts (not from its record arrival).
const COMPLETE_CAP: Duration = Duration::from_secs(6);
/// Reveal may trail the delivered-record frontier by at most this many records
/// before older groups are caught up (completed) immediately.
pub(crate) const MAX_RECORD_LAG: usize = 2;
/// Fallback pacing over the gap since the previous record bounds the
/// effective speed to `[rate / 4, rate]` graphemes per playback second.
const FALLBACK_SPEED_FLOOR: f64 = 0.25;
const LINE_STEP_MS: u128 = 65;

pub(super) struct Reveal<'a> {
    pub player: &'a Playback,
    pub rate: u32,
    pub pending: bool,
    pub activity: Option<&'a Activity>,
    pub session: Option<&'a Session>,
    now: Duration,
    frontier: usize,
    /// Earliest playback-elapsed coordinate at which the next group may start.
    /// `None` means no earlier group constrains it.
    ready_at: Option<Duration>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Text,
    Output,
    Lines,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pace {
    Instant,
    Fraction(Duration),
    Lines,
}

pub(super) struct GroupPlan {
    pub complete: bool,
    pub started: bool,
    pub age: Duration,
    pub pace: Pace,
    pub units: usize,
}

impl<'a> Reveal<'a> {
    pub fn new(
        player: &'a Playback,
        rate: u32,
        activity: Option<&'a Activity>,
        session: Option<&'a Session>,
    ) -> Self {
        Self {
            player,
            rate,
            pending: false,
            activity,
            session,
            now: player.elapsed(),
            frontier: player.delivered_records(),
            ready_at: None,
        }
    }

    /// Schedule one reveal group in document order. `units` is rendered
    /// graphemes for `Text`, rendered lines for `Lines`, and ignored for
    /// `Output`.
    pub fn plan_group(&mut self, record: usize, unit: Unit, units: usize) -> GroupPlan {
        let (pace, threshold) = self.pacing(record, unit, units);
        let Some(age) = self.player.age(record) else {
            self.ready_at = None;
            return GroupPlan {
                complete: true,
                started: true,
                age: threshold,
                pace,
                units,
            };
        };
        let record_at = self.now.saturating_sub(age);
        let start = self
            .ready_at
            .map_or(record_at, |ready| ready.max(record_at));
        if start > self.now {
            self.ready_at = Some(start + threshold);
            return GroupPlan {
                complete: false,
                started: false,
                age: Duration::ZERO,
                pace,
                units,
            };
        }
        if self.frontier.saturating_sub(record) > MAX_RECORD_LAG {
            self.ready_at = Some(self.now);
            return GroupPlan {
                complete: true,
                started: true,
                age: threshold,
                pace,
                units,
            };
        }
        let effective = self.now.saturating_sub(start);
        let complete = effective >= threshold;
        self.ready_at = Some(start + threshold);
        GroupPlan {
            complete,
            started: true,
            age: effective,
            pace,
            units,
        }
    }

    fn pacing(&self, record: usize, unit: Unit, units: usize) -> (Pace, Duration) {
        match unit {
            Unit::Output => (Pace::Instant, Duration::ZERO),
            Unit::Lines => {
                let threshold = if units <= 1 {
                    Duration::ZERO
                } else {
                    (Duration::from_millis(LINE_STEP_MS as u64) * (units - 1) as u32)
                        .min(COMPLETE_CAP)
                };
                (Pace::Lines, threshold)
            }
            Unit::Text => {
                if units <= 1 {
                    return (Pace::Instant, Duration::ZERO);
                }
                if let Some(span) = self.generation_span(record) {
                    let threshold = fraction(span, units).min(COMPLETE_CAP);
                    return (Pace::Fraction(span), threshold);
                }
                let gap = self.player.record_gap(record).unwrap_or(Duration::ZERO);
                let rate = f64::from(self.rate.max(1));
                let count = units as f64;
                // Duration is bounded so a tiny gap cannot reveal faster than
                // the configured rate and a huge gap cannot slow below a
                // quarter of that rate; the 6 s cap bounds both further.
                let min_duration = count / rate;
                let max_duration = count / (rate * FALLBACK_SPEED_FLOOR);
                let seconds = gap
                    .as_secs_f64()
                    .clamp(min_duration, max_duration.max(min_duration));
                let pace = Duration::from_secs_f64(seconds);
                let threshold = fraction(pace, units).min(COMPLETE_CAP);
                (Pace::Fraction(pace), threshold)
            }
        }
    }

    fn generation_span(&self, record: usize) -> Option<Duration> {
        let mut activities: Vec<&Activity> = Vec::new();
        if let Some(activity) = self.activity {
            activities.push(activity);
        }
        if let Some(session) = self.session {
            for activity in &session.activities {
                let activity = activity.as_ref();
                if !activities
                    .iter()
                    .any(|existing| std::ptr::eq(*existing, activity))
                {
                    activities.push(activity);
                }
            }
        }
        if let Some(span) = record_span(&activities, record) {
            return Some(span);
        }
        // A block's observation line can belong to a derived activity (for
        // example a tool call) whose request timing lives on its Model parent
        // or another activity that owns the same line.
        for activity in &activities {
            if !activity_has_line(activity, record) {
                continue;
            }
            if let Some(span) = activity_span(activity) {
                return Some(span);
            }
            if let Some(session) = self.session {
                if let Some(span) = linked_span(session, activity) {
                    return Some(span);
                }
            }
        }
        None
    }

    /// Unsequenced completion check for gates whose content group was filtered
    /// out of the visible document. Tool output is instant.
    pub fn complete_raw(&self, record: usize, unit: Unit, units: usize) -> bool {
        let Some(age) = self.player.age(record) else {
            return true;
        };
        if age >= COMPLETE_CAP || units == 0 {
            return true;
        }
        let (_, threshold) = self.pacing(record, unit, units);
        age >= threshold
    }

    /// Returns whether the rendered group was fully revealed. An unstarted
    /// group removes its lines but remains incomplete.
    pub fn apply_plan(
        &self,
        lines: &mut Vec<Line<'static>>,
        start: usize,
        plan: &GroupPlan,
        unit: Unit,
    ) -> bool {
        if plan.complete {
            return true;
        }
        if start == lines.len() {
            return true;
        }
        if !plan.started {
            lines.truncate(start);
            return false;
        }
        if plan.units == 0 {
            return true;
        }
        if matches!(unit, Unit::Lines) {
            let end = start + 1 + (plan.age.as_millis() / LINE_STEP_MS) as usize;
            let complete = end >= lines.len();
            lines.truncate(end);
            return complete;
        }
        let count = match plan.pace {
            Pace::Instant => plan.units,
            Pace::Fraction(span) => {
                if span.is_zero() {
                    plan.units
                } else {
                    1 + (plan.age.as_secs_f64() / span.as_secs_f64() * plan.units as f64) as usize
                }
            }
            Pace::Lines => unreachable!(),
        };
        let clipped = clip(lines, start, count);
        !clipped
    }
}

fn fraction(duration: Duration, units: usize) -> Duration {
    if units <= 1 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64(duration.as_secs_f64() * (units - 1) as f64 / units as f64)
}

fn activity_span(activity: &Activity) -> Option<Duration> {
    activity.records.iter().rev().find_map(|r| {
        let first = r.native.get("time_to_first_token_ms")?.as_u64()?;
        let ms = r.duration_ms?.checked_sub(first)?;
        (ms > 0).then(|| Duration::from_millis(ms))
    })
}

fn record_span(activities: &[&Activity], record: usize) -> Option<Duration> {
    activities
        .iter()
        .flat_map(|activity| activity.records.iter())
        .filter(|r| r.line == record)
        .find_map(|r| {
            let first = r.native.get("time_to_first_token_ms")?.as_u64()?;
            let ms = r.duration_ms?.checked_sub(first)?;
            (ms > 0).then(|| Duration::from_millis(ms))
        })
}

fn activity_has_line(activity: &Activity, record: usize) -> bool {
    activity.records.iter().any(|r| r.line == record)
        || activity.details.iter().any(|o| o.line == record)
}

fn linked_span(session: &Session, activity: &Activity) -> Option<Duration> {
    let mut pending: Vec<&str> = activity
        .links
        .iter()
        .filter_map(|link| match link {
            Link::RequestedBy(parent) | Link::Parent { parent, .. } => Some(parent.as_str()),
            _ => None,
        })
        .collect();
    let mut seen = 0usize;
    while let Some(parent) = pending.pop() {
        if seen > 32 {
            break;
        }
        seen += 1;
        let Some(activity) = session
            .activities
            .iter()
            .map(|activity| activity.as_ref())
            .find(|activity: &&Activity| activity.id == parent)
        else {
            continue;
        };
        if let Some(span) = activity_span(activity) {
            return Some(span);
        }
        pending.extend(activity.links.iter().filter_map(|link| match link {
            Link::RequestedBy(parent) | Link::Parent { parent, .. } => Some(parent.as_str()),
            _ => None,
        }));
    }
    None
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
