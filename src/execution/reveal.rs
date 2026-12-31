//! Clip freshly formatted content only. No text buffers survive a frame.
use crate::detail_settings::SectionKind;
use crate::session::playback::Playback;
use crate::session::{document, semantic, Activity, Kind, Link, Session};
use ratatui::text::Line;
use std::collections::BTreeMap;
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
    schedule: Option<RevealSchedule>,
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
            schedule: None,
        }
    }

    pub fn set_schedule(&mut self, schedule: Option<RevealSchedule>) {
        self.schedule = schedule;
    }

    /// Schedule one reveal group in document order. GEV request text groups
    /// use their precomputed slice of the request window; everything else
    /// keeps the record-age pacing rules.
    pub fn plan_group(&mut self, record: usize, unit: Unit, units: usize) -> GroupPlan {
        let scheduled = self
            .schedule
            .as_mut()
            .and_then(|schedule| schedule.take(record, unit));
        if let Some(pacing) = scheduled {
            return self.plan_request_group(record, units, pacing);
        }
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

    fn plan_request_group(
        &mut self,
        record: usize,
        units: usize,
        pacing: ScheduledPacing,
    ) -> GroupPlan {
        let pace = Pace::Fraction(pacing.share);
        let threshold = fraction(pacing.share, units).min(COMPLETE_CAP);
        if self.player.revealed(record) {
            self.ready_at = None;
            return GroupPlan {
                complete: true,
                started: true,
                age: threshold,
                pace,
                units,
            };
        }
        let start = self
            .ready_at
            .map_or(pacing.window_start, |ready| ready.max(pacing.window_start));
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
        if self.now >= pacing.window_end {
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

#[derive(Clone, Copy)]
struct ScheduledPacing {
    window_start: Duration,
    window_end: Duration,
    /// Total duration allocated to this group within the request window.
    share: Duration,
}

struct ScheduleEntry {
    record: usize,
    unit: Unit,
    pacing: Option<ScheduledPacing>,
}

/// Request-window pacing for the reveal groups of one document. One GEV
/// request's generation span is split between its visible document sections.
pub(crate) struct RevealSchedule {
    entries: Vec<ScheduleEntry>,
    next: usize,
}

impl RevealSchedule {
    /// Scan reveal groups in document order and allocate GEV request spans.
    /// `respect_collapsed` mirrors Detail Body visibility; search scans the
    /// unfiltered document and passes `false`.
    pub(crate) fn for_document(
        document: &document::Document,
        session: &Session,
        player: &Playback,
        respect_collapsed: bool,
    ) -> Self {
        let mut raw: Vec<RawGroup> = Vec::new();
        let mut requests: BTreeMap<usize, Option<RequestInfo>> = BTreeMap::new();
        let mut index = 0usize;
        let mut collapsed = false;
        let mut section_kind = None;
        while index < document.blocks.len() {
            let block = &document.blocks[index];
            if matches!(block.kind, document::BlockKind::Section(_)) {
                collapsed = block.collapsed;
                section_kind = block.section_kind;
                index += 1;
                continue;
            }
            if respect_collapsed && collapsed {
                index += 1;
                continue;
            }
            if block.gate.is_some() {
                index += 1;
                continue;
            }
            let Some(spec) = block.reveal else {
                index += 1;
                continue;
            };
            let mut weight = 0usize;
            while index < document.blocks.len()
                && !matches!(document.blocks[index].kind, document::BlockKind::Section(_))
                && document.blocks[index].reveal == Some(spec)
            {
                weight = weight.saturating_add(block_weight(&document.blocks[index].kind, spec.unit));
                index += 1;
            }
            let unit = schedule_unit(spec.unit);
            let request = if unit == Unit::Text {
                *requests
                    .entry(spec.record)
                    .or_insert_with(|| request_window(session, player, spec.record))
            } else {
                None
            };
            raw.push(RawGroup {
                record: spec.record,
                unit,
                thinking: section_kind == Some(SectionKind::Thinking),
                weight: weight.max(1),
                request,
            });
        }

        let mut request_groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, group) in raw.iter().enumerate() {
            if let Some(request) = group.request {
                request_groups
                    .entry(request.end_line)
                    .or_default()
                    .push(index);
            }
        }
        let mut pacings: Vec<Option<ScheduledPacing>> = vec![None; raw.len()];
        for indices in request_groups.into_values() {
            let Some(request) = raw[indices[0]].request else {
                continue;
            };
            let span = request
                .window_end
                .saturating_sub(request.window_start);
            let weights: Vec<usize> = indices
                .iter()
                .map(|&index| raw[index].weight.max(1))
                .collect();
            let mut fractions = vec![0.0f64; indices.len()];
            if let Some(ratio) = request.thinking_ratio {
                let thinking: Vec<usize> = (0..indices.len())
                    .filter(|&position| raw[indices[position]].thinking)
                    .collect();
                let remaining: Vec<usize> = (0..indices.len())
                    .filter(|&position| !raw[indices[position]].thinking)
                    .collect();
                distribute(&mut fractions, &thinking, ratio, &weights);
                distribute(
                    &mut fractions,
                    &remaining,
                    1.0 - ratio,
                    &weights,
                );
            } else {
                let all: Vec<usize> = (0..indices.len()).collect();
                distribute(&mut fractions, &all, 1.0, &weights);
            }
            for (position, &index) in indices.iter().enumerate() {
                let share = span.mul_f64(fractions[position].clamp(0.0, 1.0));
                pacings[index] = Some(ScheduledPacing {
                    window_start: request.window_start,
                    window_end: request.window_end,
                    share,
                });
            }
        }
        let entries = raw
            .into_iter()
            .enumerate()
            .map(|(index, group)| ScheduleEntry {
                record: group.record,
                unit: group.unit,
                pacing: pacings[index],
            })
            .collect();
        Self { entries, next: 0 }
    }

    fn take(&mut self, record: usize, unit: Unit) -> Option<ScheduledPacing> {
        while let Some(entry) = self.entries.get(self.next) {
            self.next += 1;
            if entry.record == record && entry.unit == unit {
                return entry.pacing;
            }
        }
        None
    }
}

struct RawGroup {
    record: usize,
    unit: Unit,
    thinking: bool,
    weight: usize,
    request: Option<RequestInfo>,
}

#[derive(Clone, Copy)]
struct RequestInfo {
    end_line: usize,
    window_start: Duration,
    window_end: Duration,
    thinking_ratio: Option<f64>,
}

fn schedule_unit(unit: document::RevealUnit) -> Unit {
    match unit {
        document::RevealUnit::Text => Unit::Text,
        document::RevealUnit::Output => Unit::Output,
        document::RevealUnit::Lines => Unit::Lines,
    }
}

fn block_weight(kind: &document::BlockKind, unit: document::RevealUnit) -> usize {
    let Some(text) = document::block_text(kind) else {
        return 1;
    };
    match unit {
        document::RevealUnit::Output => 0,
        document::RevealUnit::Lines => text.lines().count().max(1),
        document::RevealUnit::Text => text
            .graphemes(true)
            .filter(|grapheme| !grapheme.contains(['\n', '\r']))
            .count(),
    }
}

fn distribute(
    fractions: &mut [f64],
    positions: &[usize],
    total: f64,
    weights: &[usize],
) {
    if positions.is_empty() || total <= 0.0 {
        return;
    }
    let sum: usize = positions.iter().map(|&position| weights[position]).sum();
    if sum == 0 {
        let share = total / positions.len() as f64;
        for &position in positions {
            fractions[position] += share;
        }
        return;
    }
    for &position in positions {
        fractions[position] += total * (weights[position] as f64 / sum as f64);
    }
}

fn request_window(session: &Session, player: &Playback, record: usize) -> Option<RequestInfo> {
    let model = model_for_record(session, record)?;
    let start = model
        .records
        .iter()
        .find(|observation| observation.event == "request_start")?;
    let end = model
        .records
        .iter()
        .find(|observation| observation.event == "request_end")?;
    end.duration_ms?;
    let ttft = end.native.get("time_to_first_token_ms")?.as_u64()?;
    let start_at = player.record_time(start.line)?;
    let end_at = player.record_time(end.line)?;
    let window_start = (start_at + Duration::from_millis(ttft))
        .min(end_at)
        .max(start_at);
    Some(RequestInfo {
        end_line: end.line,
        window_start,
        window_end: end_at,
        thinking_ratio: usage_ratio(model),
    })
}

fn usage_ratio(activity: &Activity) -> Option<f64> {
    let usage = activity.round.as_ref()?.usage.as_ref()?;
    let tokens = semantic::tokens(usage);
    let completion = tokens.output?;
    let reasoning = tokens.reasoning?;
    (completion > 0).then(|| (reasoning as f64 / completion as f64).clamp(0.0, 1.0))
}

fn model_for_record<'a>(session: &'a Session, record: usize) -> Option<&'a Activity> {
    if let Some(model) = session
        .activities
        .iter()
        .map(|activity| activity.as_ref())
        .find(|activity| activity.kind == Kind::Model && activity_has_line(activity, record))
    {
        return Some(model);
    }
    for activity in session.activities.iter().map(|activity| activity.as_ref()) {
        if !activity_has_line(activity, record) {
            continue;
        }
        if let Some(model) = linked_model(session, activity) {
            return Some(model);
        }
    }
    None
}

fn linked_model<'a>(session: &'a Session, activity: &Activity) -> Option<&'a Activity> {
    let mut pending: Vec<String> = activity
        .links
        .iter()
        .filter_map(|link| match link {
            Link::RequestedBy(parent) | Link::Parent { parent, .. } => Some(parent.clone()),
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
            .find(|activity| activity.id == parent)
        else {
            continue;
        };
        if activity.kind == Kind::Model {
            return Some(activity);
        }
        pending.extend(activity.links.iter().filter_map(|link| match link {
            Link::RequestedBy(parent) | Link::Parent { parent, .. } => Some(parent.clone()),
            _ => None,
        }));
    }
    None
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
