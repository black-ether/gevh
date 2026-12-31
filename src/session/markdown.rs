//! Presentation-independent Markdown serialization of authoritative session data.
//!
//! The serializer reads semantic activities, occurrences and evidence directly.
//! It never inspects rendered terminal cells, viewport state or Detail filters.

use super::access::{
    ActivityResource, ContextDirection, ContextOccurrence, Diagnostic, RoundResource, SessionAccess,
};
use super::document::{self, BlockKind, Document};
use super::group::{ActionGroup, InferenceGroup, MemberRelation};
use super::semantic::{self, Content, ResponseTiming, SemanticActivity};
use super::TurnResource;
use super::{
    Evidence, Link, Observation, Occurrence, Session, SessionMetadata, SessionRepository,
    SessionTitle, TurnState, UsageSummary,
};
use crate::detail_settings::DetailSettings;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// Markdown formatter over one authoritative session snapshot.
#[derive(Clone, Copy)]
pub struct MarkdownSerializer<'a> {
    access: SessionAccess<'a>,
}

impl<'a> MarkdownSerializer<'a> {
    pub fn new(session: &'a Session) -> Self {
        Self {
            access: SessionAccess::new(session),
        }
    }

    /// Complete Markdown document for one activity, including metadata and evidence.
    pub fn activity(&self, id: &str) -> Option<String> {
        let activity = self.access.activity(id)?;
        let mut out = String::new();
        write_activity(&mut out, &self.access, activity, 1, true);
        Some(out)
    }

    /// Markdown for one activity's content only, without its outer metadata.
    pub fn activity_content(&self, id: &str) -> Option<String> {
        let activity = self.access.activity(id)?;
        let view = activity.semantic();
        let mut out = String::new();
        if !write_semantic_content(&mut out, self.access.session(), &view, 2) {
            push_line(&mut out, "No content recorded");
        }
        Some(out)
    }

    /// Complete chronological Execution content for the whole session.
    pub fn execution(&self) -> String {
        let mut out = String::new();
        let info = self.access.info();
        heading(&mut out, 1, "Session");
        push_line(&mut out, &format!("- Source: {}", inline_code(info.source)));
        if let Some(id) = info.session_id {
            push_line(&mut out, &format!("- Session ID: {}", inline_code(id)));
        }
        if let Some(id) = info.thread_id {
            push_line(&mut out, &format!("- Thread ID: {}", inline_code(id)));
        }
        write_session_metadata(&mut out, info.metadata);
        push_line(&mut out, &format!("- Activities: {}", info.activity_count));
        push_line(&mut out, &format!("- Model rounds: {}", info.round_count));
        push_line(
            &mut out,
            &format!("- Diagnostics: {}", info.diagnostic_count),
        );
        out.push('\n');

        let diagnostics: Vec<_> = self.access.diagnostics().collect();
        if !diagnostics.is_empty() {
            heading(&mut out, 2, "Diagnostics");
            write_diagnostics(&mut out, &diagnostics);
        }

        let session = self.access.session();
        let projection = super::wall_projection(session);
        let absorbed: std::collections::BTreeSet<&str> = projection
            .actions
            .values()
            .map(|action| action.command.as_str())
            .collect();
        let mut exported = 0usize;
        for activity in self.access.activities() {
            if absorbed.contains(activity.id()) {
                continue;
            }
            exported += 1;
            if let Some(action) = projection.action(activity.id()) {
                let view = activity.semantic();
                let label = session
                    .semantic_activity(&action.command)
                    .map(|command| document::presentation_label(session, &command))
                    .unwrap_or_else(|| document::presentation_label(session, &view));
                heading(
                    &mut out,
                    2,
                    &format!("Activity {} · {}", exported, one_line(&label)),
                );
                if let Some(body) = action_export_body(session, action) {
                    out.push_str(&body);
                }
                continue;
            }
            let view = activity.semantic();
            let label = document::presentation_label(session, &view);
            heading(
                &mut out,
                2,
                &format!("Activity {} · {}", exported, one_line(&label)),
            );
            write_activity_body(&mut out, &self.access, activity, &view, 2, false);
        }
        out
    }

    /// Complete Markdown document for one semantic Execution, including its
    /// operations and raw evidence. Large result payloads stay in the explicit
    /// Evidence/metadata serialization rather than being duplicated by other
    /// representations.
    pub fn execution_detail(&self, id: &str) -> Option<String> {
        let execution = self.access.execution(id)?;
        let session = self.access.session();
        let view = execution.semantic();
        let label = document::presentation_label(session, &view);
        let mut out = String::new();
        heading(&mut out, 1, &format!("Execution · {}", one_line(&label)));
        push_line(
            &mut out,
            &format!("- Execution ID: {}", inline_code(execution.id())),
        );
        if let Some(invocation) = execution.invocation_id() {
            push_line(
                &mut out,
                &format!("- Invocation ID: {}", inline_code(&invocation)),
            );
        }
        if let Some(round) = execution.round() {
            if let Some(turn) = round.parent_turn() {
                push_line(
                    &mut out,
                    &format!("- Turn: {:02} · {}", turn.number(), inline_code(turn.id())),
                );
            } else if let Some(turn) = round.turn_id() {
                push_line(&mut out, &format!("- Turn: {}", inline_code(turn)));
            } else {
                push_line(&mut out, "- Turn: Unavailable");
            }
            push_line(
                &mut out,
                &format!(
                    "- Round: {:02} · {}",
                    round.number(),
                    inline_code(round.id())
                ),
            );
        } else {
            if let Some(turn) = execution.turn() {
                push_line(&mut out, &format!("- Turn: {}", inline_code(turn)));
            } else {
                push_line(&mut out, "- Turn: Unavailable");
            }
            push_line(&mut out, "- Round: Unavailable");
        }
        push_line(
            &mut out,
            &format!("- Status: {}", status_name(execution.status())),
        );
        push_line(
            &mut out,
            &format!(
                "- Association evidence: {}",
                execution.association_evidence().as_str()
            ),
        );
        push_line(
            &mut out,
            &format!(
                "- Invocation evidence: {}",
                execution.invocation_evidence().as_str()
            ),
        );
        push_line(
            &mut out,
            &format!(
                "- Result evidence: {}",
                execution
                    .result_evidence()
                    .map(|evidence| evidence.as_str())
                    .unwrap_or("Unavailable")
            ),
        );
        write_activity_metadata(&mut out, &self.access, execution.activity(), &view, true);
        heading(&mut out, 2, "Content");
        let document = document::execution(session, &execution);
        write_document(&mut out, &document, 3, true);
        heading(&mut out, 2, "Evidence");
        for occurrence in execution.details() {
            write_occurrence_fields(&mut out, occurrence);
            out.push('\n');
        }
        for command in execution.commands() {
            let command_view = command.semantic();
            heading(
                &mut out,
                3,
                &format!(
                    "Command · {} · {}",
                    inline_code(command.id()),
                    document::presentation_label(session, &command_view)
                ),
            );
            write_activity_metadata(&mut out, &self.access, command, &command_view, false);
            for occurrence in command.details() {
                write_occurrence_fields(&mut out, occurrence);
                out.push('\n');
            }
        }
        heading(&mut out, 3, "Original invocation · raw");
        if let Some(invocation) = execution.invocation() {
            write_fenced(
                &mut out,
                &serde_json::to_string_pretty(invocation).unwrap_or_default(),
                "json",
            );
        } else {
            push_line(&mut out, "Invocation content unavailable");
        }
        if let Some(wrapper) = execution.wrapper() {
            if let Some(text) = wrapper.text() {
                write_fenced(&mut out, text, "text");
            }
        }
        if let Some(result) = execution.result() {
            heading(&mut out, 3, "Execution result · raw");
            write_fenced(
                &mut out,
                &serde_json::to_string_pretty(result).unwrap_or_default(),
                "json",
            );
        }
        let unresolved = execution.unresolved_results();
        if !unresolved.is_empty() {
            heading(&mut out, 3, "Unresolved result · raw");
            for result in unresolved {
                if let Some(value) = result.value() {
                    write_fenced(
                        &mut out,
                        &serde_json::to_string_pretty(value).unwrap_or_default(),
                        "json",
                    );
                } else if let Some(text) = result.text() {
                    write_fenced(&mut out, text, "text");
                }
            }
        }
        write_relationships(&mut out, &self.access, execution.activity());
        Some(out)
    }

    /// Concise Execution Detail body using default presentation settings.
    pub fn execution_detail_content(&self, id: &str) -> Option<String> {
        let execution = self.access.execution(id)?;
        let mut document = document::execution(self.access.session(), &execution);
        document.apply_detail_settings(&DetailSettings::default(), &BTreeMap::new());
        let mut out = String::new();
        write_document(&mut out, &document, 2, false);
        Some(out)
    }

    /// Markdown for all Context rounds with their ordered occurrence lists.
    pub fn context(&self) -> String {
        let mut out = String::new();
        let info = self.access.info();
        heading(&mut out, 1, "Context");
        push_line(&mut out, &format!("- Source: {}", inline_code(info.source)));
        if let Some(id) = info.session_id {
            push_line(&mut out, &format!("- Session ID: {}", inline_code(id)));
        }
        if let Some(id) = info.thread_id {
            push_line(&mut out, &format!("- Thread ID: {}", inline_code(id)));
        }
        push_line(&mut out, &format!("- Model rounds: {}", info.round_count));
        out.push('\n');
        for round in self.access.rounds() {
            write_round(&mut out, &self.access, round, 2);
        }
        out
    }

    /// Markdown for one round and its ordered inputs and outputs.
    pub fn context_round(&self, id: &str) -> Option<String> {
        let round = self.access.round(id)?;
        let mut out = String::new();
        write_round(&mut out, &self.access, round, 1);
        Some(out)
    }

    /// Semantic body of one round's ordered inputs and outputs, without metadata.
    pub fn context_round_content(&self, id: &str) -> Option<String> {
        let round = self.access.round(id)?;
        let mut out = String::new();
        for occurrence in round.inputs().chain(round.outputs()) {
            write_occurrence_content(&mut out, &self.access, occurrence, 2);
        }
        if out.is_empty() {
            let document = document::round_header(&round);
            write_document(&mut out, &document, 2, false);
        }
        Some(out)
    }

    /// Complete Markdown document for one round-specific occurrence.
    pub fn context_occurrence(
        &self,
        round_id: &str,
        direction: ContextDirection,
        index: usize,
    ) -> Option<String> {
        let occurrence = self.access.context_occurrence(round_id, direction, index)?;
        let mut out = String::new();
        write_occurrence_document(&mut out, &self.access, occurrence, 1, true);
        Some(out)
    }

    /// Markdown for one occurrence's content only.
    pub fn context_occurrence_content(
        &self,
        round_id: &str,
        direction: ContextDirection,
        index: usize,
    ) -> Option<String> {
        let occurrence = self.access.context_occurrence(round_id, direction, index)?;
        let mut out = String::new();
        write_occurrence_content(&mut out, &self.access, occurrence, 2);
        Some(out)
    }

    /// Complete Markdown document for one Turn, including its direct evidence
    /// and child round references. Child Round documents are never concatenated.
    pub fn turn(&self, id: &str) -> Option<String> {
        let turn = self.access.turn(id)?;
        let mut out = String::new();
        heading(
            &mut out,
            1,
            &format!(
                "Turn {:02} · {}",
                turn.number(),
                turn_state_label(turn.state())
            ),
        );
        push_line(&mut out, &format!("- Turn ID: {}", inline_code(turn.id())));
        push_line(
            &mut out,
            &format!("- State: {}", turn_state_label(turn.state())),
        );
        push_line(
            &mut out,
            &format!(
                "- Started: {}",
                turn.started_at_ms()
                    .map(|ms| timestamp(&ms.to_string()))
                    .unwrap_or_else(|| "Unavailable".into())
            ),
        );
        if let Some(completed) = turn.completed_at_ms() {
            push_line(
                &mut out,
                &format!("- Completed: {}", timestamp(&completed.to_string())),
            );
        }
        push_line(
            &mut out,
            &format!(
                "- Duration: {}",
                match turn.duration() {
                    Some((duration, source)) => format!(
                        "{} · {}",
                        elapsed(duration),
                        match source {
                            semantic::DurationSource::Recorded => "Recorded",
                            semantic::DurationSource::Timestamps => "From timestamps",
                            semantic::DurationSource::InferredWrapper => "Inferred wrapper",
                        }
                    ),
                    None => "Unavailable".into(),
                }
            ),
        );
        let summary = turn.usage_summary();
        push_line(
            &mut out,
            &format!("- Tokens: {}", usage_summary_text(&summary)),
        );
        if summary.partial {
            let detail = if summary.rounds_missing_usage > 0 {
                format!(
                    "{} of {} rounds recorded",
                    summary.rounds_with_usage, summary.rounds_total
                )
            } else {
                "some fields missing".into()
            };
            push_line(&mut out, &format!("- Usage: partial · {detail}"));
        }
        let counts = turn.counts();
        push_line(
            &mut out,
            &format!(
                "- Rounds: {} · Executions: {} · Commands: {}",
                counts.rounds, counts.executions, counts.commands
            ),
        );
        push_line(
            &mut out,
            &format!("- Source: {}", inline_code(&self.access.session().source)),
        );
        out.push('\n');
        let document = document::turn(self.access.session(), &turn);
        write_document(&mut out, &document, 2, true);
        heading(&mut out, 2, "Evidence");
        for message in turn.requests() {
            write_occurrence_fields(&mut out, message.occurrence());
            if let Some(round) = message.round_id() {
                push_line(
                    &mut out,
                    &format!(
                        "  - Round: {} · {:?}",
                        inline_code(round),
                        message.round_evidence()
                    ),
                );
            }
            out.push('\n');
        }
        for answer in turn.final_answers() {
            write_occurrence_fields(&mut out, answer.occurrence());
            out.push('\n');
        }
        for observation in turn.observations() {
            push_line(
                &mut out,
                &format!(
                    "- Observed: line {} · {}",
                    observation.line, observation.event
                ),
            );
        }
        Some(out)
    }

    /// Concise Turn Detail body using default presentation settings.
    pub fn turn_content(&self, id: &str) -> Option<String> {
        let turn = self.access.turn(id)?;
        let mut document = document::turn(self.access.session(), &turn);
        document.apply_detail_settings(&DetailSettings::default(), &BTreeMap::new());
        let mut out = String::new();
        write_document(&mut out, &document, 2, true);
        Some(out)
    }

    /// Readable full-session transcript composed sequentially from the shared
    /// semantic resources and Detail document builders with default settings.
    pub fn transcript(&self) -> String {
        transcript_with_settings(self.access.session(), &DetailSettings::default())
    }
}

fn ensure_blank(out: &mut String) {
    if out.is_empty() || out.ends_with("\n\n") {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

fn heading(out: &mut String, level: usize, title: &str) {
    ensure_blank(out);
    let level = level.clamp(1, 6);
    out.push_str(&"#".repeat(level));
    out.push(' ');
    out.push_str(&one_line(title));
    out.push_str("\n\n");
}

fn status_name(status: super::semantic::Status) -> &'static str {
    match status {
        super::semantic::Status::Unknown => "Unknown",
        super::semantic::Status::Running => "Running",
        super::semantic::Status::Incomplete => "Incomplete",
        super::semantic::Status::Completed => "Completed",
        super::semantic::Status::Failed => "Failed",
        super::semantic::Status::Cancelled => "Cancelled",
    }
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn push_line(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

fn write_text_block(out: &mut String, text: &str) {
    ensure_blank(out);
    out.push_str(text);
    if !text.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
}

pub(super) fn inline_code(text: &str) -> String {
    let mut max = 0usize;
    let mut run = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            run += 1;
            max = max.max(run);
        } else {
            run = 0;
        }
    }
    let ticks = "`".repeat(max + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

pub(super) fn write_fenced(out: &mut String, content: &str, language: &str) {
    ensure_blank(out);
    let mut max = 0usize;
    let mut run = 0usize;
    for ch in content.chars() {
        if ch == '`' {
            run += 1;
            max = max.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat((max + 1).max(3));
    out.push_str(&fence);
    out.push_str(language);
    out.push('\n');
    out.push_str(content);
    if !content.is_empty() && !content.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&fence);
    out.push_str("\n\n");
}

fn elapsed(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms == 0 && !duration.is_zero() {
        return "<1 ms".into();
    }
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59999 => format!("{}.{:03} s", ms / 1000, ms % 1000),
        _ => format!("{} min {}.{:03} s", ms / 60000, ms / 1000 % 60, ms % 1000),
    }
}

fn clock(raw: &str) -> Option<time::OffsetDateTime> {
    use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};
    if let Ok(ms) = raw.parse::<i64>() {
        return OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok();
    }
    OffsetDateTime::parse(raw, &Rfc3339)
        .ok()?
        .checked_to_offset(UtcOffset::UTC)
}

pub(super) fn observed(t: time::OffsetDateTime, date: bool) -> String {
    let prefix = if date {
        format!("{:04}-{:02}-{:02} ", t.year(), u8::from(t.month()), t.day())
    } else {
        String::new()
    };
    format!(
        "{prefix}{:02}:{:02}:{:02}.{:03}",
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

fn timestamp(raw: &str) -> String {
    if raw.parse::<i64>().is_ok() {
        if let Some(t) = clock(raw) {
            return format!("{} UTC", observed(t, true));
        }
    }
    raw.to_owned()
}

fn observation_line(first: Option<&str>, last: Option<&str>) -> Option<String> {
    let first = first.and_then(clock);
    let last = last.and_then(clock);
    Some(match (first, last) {
        (Some(a), Some(b)) if a != b => {
            let date = a.date() != b.date();
            format!("{} – {} UTC", observed(a, date), observed(b, date))
        }
        (Some(a), _) => format!("{} UTC", observed(a, false)),
        (_, Some(b)) => format!("{} UTC", observed(b, false)),
        _ => return None,
    })
}

fn usage_text(usage: Option<&semantic::Tokens>) -> String {
    let Some(u) = usage else {
        return "unknown".into();
    };
    let parts: Vec<_> = [
        ("input", u.input),
        ("output", u.output),
        ("cached input", u.cached_input),
        ("cache write", u.cache_write),
        ("reasoning", u.reasoning),
        ("total", u.total),
    ]
    .into_iter()
    .filter_map(|(label, count)| count.map(|n| format!("{n} {label}")))
    .collect();
    if parts.is_empty() {
        "unknown".into()
    } else {
        parts.join(" · ")
    }
}

fn session_title(title: &SessionTitle) -> String {
    match title {
        SessionTitle::Established(title) => title.clone(),
        SessionTitle::Cleared => "Cleared".into(),
        SessionTitle::Unavailable => "Unavailable".into(),
    }
}

fn write_session_metadata(out: &mut String, metadata: &SessionMetadata) {
    push_line(out, &format!("- Title: {}", session_title(&metadata.title)));
    match &metadata.repository {
        SessionRepository::Unavailable => push_line(out, "- Repository: Unavailable"),
        SessionRepository::Cleared => push_line(out, "- Repository: Cleared"),
        SessionRepository::Present(repository) => {
            push_line(out, "- Repository:");
            if let Some(root) = &repository.root {
                push_line(out, &format!("  - Root: {}", inline_code(root)));
            }
            if let Some(name) = &repository.name {
                push_line(out, &format!("  - Name: {}", inline_code(name)));
            }
            if let Some(working_dir) = &repository.working_dir {
                push_line(
                    out,
                    &format!("  - Working directory: {}", inline_code(working_dir)),
                );
            }
            if let Some(branch) = &repository.branch {
                push_line(out, &format!("  - Branch: {}", inline_code(branch)));
            }
            if repository.detached {
                push_line(out, "  - Detached: true");
            }
            if let Some(head) = &repository.head {
                push_line(out, &format!("  - HEAD: {}", inline_code(head)));
            }
            if repository.file_status.state != super::RepositoryFileState::Unavailable {
                push_line(
                    out,
                    &format!("  - File status: {}", repository.file_status.state.as_str()),
                );
            }
        }
    }
    if let Some(working_dir) = &metadata.working_dir {
        push_line(
            out,
            &format!("- Working directory: {}", inline_code(working_dir)),
        );
    }
}

fn write_diagnostics(out: &mut String, diagnostics: &[Diagnostic<'_>]) {
    for diagnostic in diagnostics {
        push_line(
            out,
            &format!(
                "- Line {}: {}",
                diagnostic.line,
                one_line(diagnostic.message)
            ),
        );
    }
    out.push('\n');
}

fn write_activity(
    out: &mut String,
    access: &SessionAccess<'_>,
    activity: ActivityResource<'_>,
    level: usize,
    include_session_diagnostics: bool,
) {
    let view = activity.semantic();
    let label = document::presentation_label(access.session(), &view);
    heading(out, level, &label);
    write_activity_body(
        out,
        access,
        activity,
        &view,
        level,
        include_session_diagnostics,
    );
}

fn write_activity_metadata(
    out: &mut String,
    access: &SessionAccess<'_>,
    activity: ActivityResource<'_>,
    view: &SemanticActivity<'_>,
    include_session_diagnostics: bool,
) {
    push_line(
        out,
        &format!("- Activity ID: {}", inline_code(activity.id())),
    );
    if let Some(index) = access
        .session()
        .semantic_projection()
        .activity_index(activity.id())
    {
        if let Some(execution) = access.session().semantic_projection().execution(index) {
            for reason in execution.unsupported_reasons() {
                push_line(out, &format!("- Codex expression: {}", inline_code(reason)));
            }
        }
    }
    if let Some(provenance) = access
        .session()
        .semantic_projection()
        .recovered_provenance
        .get(activity.id())
    {
        for line in provenance {
            push_line(out, &format!("- {}", one_line(line)));
        }
    }
    push_line(out, &format!("- Kind: {:?}", activity.kind()));
    push_line(out, &format!("- Label: {}", one_line(view.label)));
    push_line(
        out,
        &format!(
            "- Category: {}",
            document::presentation_category(access.session(), view).label()
        ),
    );
    if let Some(turn) = activity.turn() {
        push_line(out, &format!("- Turn: {}", inline_code(turn)));
    }
    push_line(out, &format!("- Status: {:?}", activity.status()));
    if include_session_diagnostics {
        push_line(
            out,
            &format!("- Source: {}", inline_code(&access.session().source)),
        );
    }
    if let Some(observed) = observation_line(
        activity.timing().first_observed,
        activity.timing().last_observed,
    ) {
        push_line(out, &format!("- Observed: {observed}"));
    }
    let timing = activity.timing();
    if let Some(started) = timing.started_at_ms {
        push_line(
            out,
            &format!("- Started: {}", timestamp(&started.to_string())),
        );
    }
    if let Some(completed) = timing.completed_at_ms {
        push_line(
            out,
            &format!("- Completed: {}", timestamp(&completed.to_string())),
        );
    }
    push_line(
        out,
        &format!(
            "- Duration: {}",
            match activity.duration() {
                Some((duration, source)) => format!(
                    "{} · {}",
                    elapsed(duration),
                    match source {
                        semantic::DurationSource::Recorded => "Recorded",
                        semantic::DurationSource::Timestamps => "From timestamps",
                        semantic::DurationSource::InferredWrapper => "Inferred wrapper",
                    }
                ),
                None => "Unavailable".into(),
            }
        ),
    );
    if let Some(first_token) = timing.first_token {
        push_line(out, &format!("- First token: {}", elapsed(first_token)));
    }
    if let Some(model) = activity.model_name() {
        push_line(out, &format!("- Model: {}", inline_code(model)));
    }
    if activity.round().is_some() {
        push_line(
            out,
            &format!("- Tokens: {}", usage_text(activity.usage().as_ref())),
        );
    }
    if let Some(number) = activity.round_number() {
        push_line(out, &format!("- Model round: {number}"));
    }
    if let Some(round) = activity.round() {
        if let Some(response_id) = &round.response_id {
            push_line(out, &format!("- Response ID: {}", inline_code(response_id)));
        }
        if let Some(window) = &round.window {
            push_line(out, &format!("- Window: {}", inline_code(window)));
        }
        if let Some(sampled) = round.sampled_through {
            push_line(out, &format!("- Sampled through: {sampled}"));
        }
    }
    match &view.content {
        Content::Model(model) => {
            if model.response_recorded {
                push_line(out, "- Response recorded: true");
            }
            if model.missing_outputs {
                push_line(out, "- Coverage: response items unavailable");
            }
            if let Some(response) = &model.response_timing {
                write_response_timing(out, response);
            }
        }
        Content::Shell(shell) => {
            if let Some(name) = shell.shell {
                push_line(out, &format!("- Shell: {}", inline_code(name)));
            }
            if let Some(cwd) = shell.cwd {
                push_line(out, &format!("- Working directory: {}", inline_code(cwd)));
            }
            for path in &shell.paths {
                push_line(out, &format!("- Path: {}", inline_code(path)));
            }
            if let Some(code) = shell.exit_code {
                push_line(out, &format!("- Exit code: {code}"));
            }
        }
        Content::Tool(tool) => {
            if let Some(duration) = tool.call_to_result {
                push_line(out, &format!("- Call to result: ≈{}", elapsed(duration)));
            }
        }
        _ => {}
    }
    for gap in activity.gaps() {
        push_line(out, &format!("- Gap: {}", one_line(gap)));
    }
    if let Some(round) = activity.round() {
        for gap in &round.gaps {
            push_line(out, &format!("- Round coverage: {}", one_line(gap)));
        }
    }
    out.push('\n');
}

fn write_activity_body(
    out: &mut String,
    access: &SessionAccess<'_>,
    activity: ActivityResource<'_>,
    view: &SemanticActivity<'_>,
    level: usize,
    include_session_diagnostics: bool,
) {
    write_activity_metadata(out, access, activity, view, include_session_diagnostics);

    let content = write_semantic_content(out, access.session(), view, level + 1);
    if !content {
        push_line(out, "No content recorded");
        out.push('\n');
    }

    heading(out, level + 1, "Evidence");
    let mut wrote = false;
    for occurrence in activity.details().iter().chain(
        activity
            .round()
            .into_iter()
            .flat_map(|round| &round.outputs),
    ) {
        wrote = true;
        write_occurrence_fields(out, occurrence);
        out.push('\n');
    }
    if !wrote {
        push_line(out, "- No occurrence metadata recorded");
        out.push('\n');
    }

    write_relationships(out, access, activity);

    if include_session_diagnostics {
        let diagnostics: Vec<_> = access.diagnostics().collect();
        if !diagnostics.is_empty() {
            heading(out, level + 1, "Session diagnostics");
            write_diagnostics(out, &diagnostics);
        }
    }
}

fn write_response_timing(out: &mut String, timing: &ResponseTiming<'_>) {
    if let Some(sampled) = timing.sampled_through {
        push_line(out, &format!("- Sampled through: {sampled}"));
    }
    push_line(
        out,
        &format!(
            "- Input to accounting: {}",
            match timing.accounting.elapsed {
                Ok(duration) => format!("≈{} · Inferred", elapsed(duration)),
                Err(gap) => format!("Unavailable · {}", timing_gap(gap)),
            }
        ),
    );
    push_line(
        out,
        &format!(
            "- Input to first output: {}",
            match timing.first_output.elapsed {
                Ok(duration) => format!("≈{} · Inferred", elapsed(duration)),
                Err(gap) => format!("Unavailable · {}", timing_gap(gap)),
            }
        ),
    );
    if let Some(warning) = timing.warning {
        push_line(
            out,
            &format!(
                "- Timing warning: {}",
                match warning {
                    semantic::TimingWarning::AccountingDelay(gap) => {
                        format!("accounting delayed by {}", elapsed(gap))
                    }
                    semantic::TimingWarning::AccountingBeforeOutput => {
                        "accounting preceded output".into()
                    }
                    semantic::TimingWarning::UncertainOutputClock => {
                        "output timestamp unavailable".into()
                    }
                    semantic::TimingWarning::CompetingWork =>
                        "other model activity overlaps".into(),
                }
            ),
        );
    }
    if let Some(input) = timing.input {
        push_line(
            out,
            &format!(
                "- Sampled input: line {} · {}",
                input.line,
                observation_value(input.timestamp)
            ),
        );
    }
    for (label, interval) in [
        ("Accounting observation", &timing.accounting),
        ("First output observation", &timing.first_output),
    ] {
        if let Some(observation) = interval.observation {
            push_line(out, &format!("- {label}: line {}", observation.line));
        }
    }
    if let Some(last) = timing
        .last_output
        .filter(|last| Some(*last) != timing.first_output.observation)
    {
        push_line(
            out,
            &format!("- Last output observation: line {}", last.line),
        );
    }
}

fn observation_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => "timestamp unavailable".into(),
    }
}

fn timing_gap(gap: semantic::TimingGap) -> &'static str {
    use semantic::TimingGap::*;
    match gap {
        NoSample => "no sampled history",
        NoFreshInput => "no fresh sampled input",
        UncertainHistory => "uncertain input history",
        AmbiguousOwnership => "ambiguous attribution",
        MissingEndpoint => "no accounting observation",
        InvalidClock => "missing or incompatible timestamps",
        Reversed => "observations out of order",
    }
}

fn write_occurrence_fields(out: &mut String, occurrence: &Occurrence) {
    push_line(
        out,
        &format!(
            "- {} · {} · line {}",
            occurrence.role,
            occurrence.evidence.as_str(),
            occurrence.line
        ),
    );
    if let Some(content_id) = &occurrence.content_id {
        push_line(out, &format!("  - Content ID: {}", inline_code(content_id)));
    }
    if let Some(phase) = &occurrence.phase {
        push_line(out, &format!("  - Phase: {}", inline_code(phase)));
    }
    if let Some(status) = &occurrence.status {
        push_line(out, &format!("  - Status: {}", inline_code(status)));
    }
    if let Some(reference) = &occurrence.reference {
        push_line(out, &format!("  - Reference: {}", inline_code(reference)));
    }
}

fn write_relationships(
    out: &mut String,
    access: &SessionAccess<'_>,
    activity: ActivityResource<'_>,
) {
    let mut wrote = false;
    for link in activity.links() {
        wrote = true;
        match link {
            Link::Parent { parent, evidence } => push_line(
                out,
                &format!("- Parent: {} · {}", inline_code(parent), evidence.as_str()),
            ),
            Link::RequestedBy(parent) => push_line(
                out,
                &format!("- Requested by: {} · Recorded", inline_code(parent)),
            ),
            Link::UnresolvedThread(thread) => push_line(
                out,
                &format!("- Unresolved thread: {}", inline_code(thread)),
            ),
            Link::ReplacesWindow(window) => {
                push_line(out, &format!("- Replaces window: {}", inline_code(window)))
            }
        }
    }
    for child in access.activities() {
        for (parent, evidence) in child.links().iter().filter_map(|link| match link {
            Link::Parent { parent, evidence } => Some((parent, *evidence)),
            Link::RequestedBy(parent) => Some((parent, Evidence::Recorded)),
            _ => None,
        }) {
            if parent == activity.id() {
                wrote = true;
                push_line(
                    out,
                    &format!(
                        "- Child: {:?} · {} · {}",
                        child.kind(),
                        inline_code(child.id()),
                        evidence.as_str()
                    ),
                );
            }
        }
    }
    if wrote {
        out.push('\n');
    }
}

fn write_semantic_content(
    out: &mut String,
    session: &Session,
    view: &SemanticActivity<'_>,
    level: usize,
) -> bool {
    let document = document::content(session, view);
    write_document(out, &document, level, true);
    true
}

fn write_document(out: &mut String, document: &Document, level: usize, include_collapsed: bool) {
    let mut collapsed = false;
    for block in &document.blocks {
        if let BlockKind::Section(title) = &block.kind {
            collapsed = block.collapsed;
            if collapsed && !include_collapsed {
                continue;
            }
            heading(out, level, title);
            continue;
        }
        if collapsed && !include_collapsed {
            continue;
        }
        write_block(out, &block.kind);
    }
}

fn write_block(out: &mut String, kind: &BlockKind) {
    match kind {
        BlockKind::Section(_) => unreachable!(),
        BlockKind::Summary(parts) => {
            let text = parts
                .iter()
                .filter(|part| {
                    !matches!(
                        part.field,
                        document::SummaryField::SessionTitle
                            | document::SummaryField::SessionRule
                            | document::SummaryField::SessionBadge
                            | document::SummaryField::SessionStarted
                            | document::SummaryField::SessionDuration
                            | document::SummaryField::SessionModel
                            | document::SummaryField::SessionTokens
                    )
                })
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            if !text.is_empty() {
                push_line(out, &format!("- {}", one_line(&text)));
            }
        }
        BlockKind::ExecutionOutcome(parts) => {
            let text = parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            if !text.is_empty() {
                push_line(out, &format!("- Outcome · {}", one_line(&text)));
            }
        }
        BlockKind::Metrics(text) => push_line(out, &format!("- {}", one_line(text))),
        BlockKind::Field { key, value, code } => {
            if let Some(language) = code {
                push_line(out, &format!("- {}:", inline_code(key)));
                out.push('\n');
                write_fenced(out, value, language);
            } else if value.contains('\n') {
                push_line(out, &format!("- {}:", inline_code(key)));
                out.push('\n');
                write_text_block(out, value);
            } else {
                push_line(out, &format!("- {}: {}", inline_code(key), value));
            }
        }
        BlockKind::Text(text) => {
            if !text.is_empty() {
                write_text_block(out, text);
            }
        }
        BlockKind::Message { parts, .. } => {
            let text = parts.join("\n");
            write_text_block(out, &text);
        }
        BlockKind::Command { language, script } => write_fenced(out, script, language),
        BlockKind::Code { language, text } => write_fenced(out, text, language),
        BlockKind::Diff(diff) => write_fenced(out, diff, "diff"),
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn open_details(out: &mut String, title: &str) {
    ensure_blank(out);
    out.push_str("<details>\n<summary>");
    out.push_str(&escape_html(&one_line(title)));
    out.push_str("</summary>\n\n");
}

fn close_details(out: &mut String) {
    ensure_blank(out);
    out.push_str("</details>\n\n");
}

/// Serialize a transcript document with depth-aware headings and folded
/// sections preserved inside HTML `<details>`. A folded parent stays open until
/// a section at its depth or shallower begins, so children never escape it.
fn write_transcript_document(out: &mut String, document: &Document, level: usize) {
    let mut folded: Vec<u8> = Vec::new();
    for block in &document.blocks {
        if let BlockKind::Section(title) = &block.kind {
            while folded
                .last()
                .is_some_and(|depth| block.section_depth <= *depth)
            {
                folded.pop();
                close_details(out);
            }
            let depth = usize::from(block.section_depth.saturating_sub(1));
            heading(out, level + depth, title);
            if block.collapsed {
                open_details(out, title);
                folded.push(block.section_depth);
            }
            continue;
        }
        write_block(out, &block.kind);
    }
    while folded.pop().is_some() {
        close_details(out);
    }
}

fn harness_label(source: &str) -> String {
    match source.split_once(':').map_or("", |(adapter, _)| adapter) {
        "" => "Unavailable".into(),
        "codex" => "Codex".into(),
        "gev" => "gev".into(),
        other => other.into(),
    }
}

fn recorded_values(session: &Session, keys: &[&str]) -> Vec<String> {
    let mut values = Vec::new();
    let mut push = |observation: &Observation| {
        for key in keys {
            let Some(value) = observation
                .native
                .get(*key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            if !values.iter().any(|existing| existing == value) {
                values.push(value.to_owned());
            }
        }
    };
    for observation in &session.records {
        push(observation);
    }
    for observation in session.turns.values().flatten() {
        push(observation);
    }
    for activity in &session.activities {
        for observation in &activity.records {
            push(observation);
        }
    }
    values
}

fn recorded_values_text(values: &[String]) -> String {
    if values.is_empty() {
        "Unavailable".into()
    } else {
        values
            .iter()
            .map(|value| inline_code(value))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn usage_summary_text(summary: &UsageSummary) -> String {
    if !summary.is_available() {
        return "Unavailable".into();
    }
    let parts: Vec<_> = [
        ("input", summary.input),
        ("output", summary.output),
        ("cached input", summary.cached_input),
        ("cache write", summary.cache_write),
        ("reasoning", summary.reasoning),
        ("total", summary.total),
    ]
    .into_iter()
    .filter_map(|(label, count)| count.map(|count| format!("{count} {label}")))
    .collect();
    if parts.is_empty() {
        return "Unavailable".into();
    }
    let mut text = parts.join(" · ");
    if summary.partial {
        text.push_str(" · partial");
    }
    text
}

fn write_transcript_header(out: &mut String, session: &Session) {
    let access = session.access();
    let info = access.info();
    let title = match &info.metadata.title {
        SessionTitle::Established(title) if !title.trim().is_empty() => Some(title.trim()),
        _ => None,
    };
    heading(out, 1, title.unwrap_or("Session"));
    push_line(
        out,
        &format!(
            "- Title: {}",
            one_line(&session_title(&info.metadata.title))
        ),
    );
    if let Some(id) = info.session_id {
        push_line(out, &format!("- Session ID: {}", inline_code(id)));
    }
    if let Some(id) = info.thread_id {
        push_line(out, &format!("- Thread ID: {}", inline_code(id)));
    }
    if info.session_id.is_none() && info.thread_id.is_none() {
        push_line(out, "- Session ID: Unavailable");
    }
    push_line(out, &format!("- Harness: {}", harness_label(&info.source)));
    let span = session.recorded_span();
    let started = span
        .map(|span| {
            format!(
                "{} UTC",
                observed(span.start.to_offset(time::UtcOffset::UTC), true)
            )
        })
        .unwrap_or_else(|| "Unavailable".into());
    push_line(out, &format!("- Started: {started}"));
    let duration = span
        .and_then(super::recorded_duration_label)
        .unwrap_or_else(|| "Unavailable".into());
    push_line(out, &format!("- Duration: {duration}"));
    let working_dir = info.metadata.working_dir.clone().or_else(|| {
        info.metadata
            .repository
            .repository()
            .and_then(|repository| repository.working_dir.clone())
    });
    push_line(
        out,
        &format!(
            "- Working directory: {}",
            working_dir
                .map(|value| inline_code(&value))
                .unwrap_or_else(|| "Unavailable".into())
        ),
    );
    let models = recorded_values(session, &["model"]);
    push_line(out, &format!("- Model: {}", recorded_values_text(&models)));
    let efforts = recorded_values(session, &["effort", "reasoning_effort"]);
    if !efforts.is_empty() {
        push_line(
            out,
            &format!("- Reasoning effort: {}", recorded_values_text(&efforts)),
        );
    }
    let versions = recorded_values(session, &["cli_version", "gev_version"]);
    if !versions.is_empty() {
        push_line(
            out,
            &format!("- Harness version: {}", recorded_values_text(&versions)),
        );
    }
    let usage = access.usage_summary();
    push_line(out, &format!("- Tokens: {}", usage_summary_text(&usage)));
    out.push('\n');
}

fn turn_state_label(state: TurnState) -> &'static str {
    match state {
        TurnState::Completed => "Completed",
        TurnState::Failed => "Failed",
        TurnState::Interrupted => "Interrupted",
        TurnState::Open => "Open",
    }
}

fn write_transcript_turn(out: &mut String, turn: &TurnResource<'_>) {
    let counts = turn.counts();
    let mut title = format!(
        "Turn {:02} · {}",
        turn.number(),
        turn_state_label(turn.state())
    );
    title.push_str(&format!(
        " · {} {}",
        counts.rounds,
        if counts.rounds == 1 {
            "round"
        } else {
            "rounds"
        }
    ));
    if counts.executions > 0 {
        title.push_str(&format!(
            " · {} {}",
            counts.executions,
            if counts.executions == 1 {
                "execution"
            } else {
                "executions"
            }
        ));
    }
    heading(out, 2, &title);
    if let Some(usage) = turn.usage() {
        push_line(out, &format!("- Tokens: {}", usage_summary_text(&usage)));
        out.push('\n');
    }
}

fn write_transcript_round(
    out: &mut String,
    session: &Session,
    round: RoundResource<'_>,
    settings: &DetailSettings,
) {
    let label = document::presentation_label(session, &round.model().semantic());
    heading(
        out,
        3,
        &format!("Round {:02} · {}", round.number(), one_line(&label)),
    );
    let mut document = document::round(session, &round);
    document.apply_detail_settings_preserving_fold(settings, &BTreeMap::new());
    write_transcript_document(out, &document, 4);
}

fn write_transcript_fallback(out: &mut String, session: &Session, settings: &DetailSettings) {
    let mut covered = BTreeSet::new();
    for (_, activity) in document::supplementary_activities(session) {
        covered.insert(activity.id().to_owned());
        if let Some(execution) = session.access().execution(activity.id()) {
            for command in execution.commands() {
                covered.insert(command.id().to_owned());
            }
        }
    }
    let wall = super::wall_projection(session);
    for id in &wall.bricks {
        if covered.contains(id) {
            continue;
        }
        let Some(view) = session.semantic_activity(id) else {
            continue;
        };
        heading(out, 2, &document::presentation_label(session, &view));
        let mut document = if let Some(action) = wall.action(id) {
            document::action(session, action)
        } else if let Some(group) = wall.group(id) {
            document::inference(session, group)
        } else {
            document::content(session, &view)
        };
        document.apply_detail_settings_preserving_fold(settings, &BTreeMap::new());
        write_transcript_document(out, &document, 3);
    }
}

/// Readable full-session Markdown transcript composed sequentially from the
/// existing session overview and Round documents. Uses one snapshot, keeps at
/// most one Round document at a time, and never invokes terminal rendering or
/// Flow state. Forensic Metadata sections are not appended.
pub(crate) fn transcript_with_settings(session: &Session, settings: &DetailSettings) -> String {
    let mut out = String::new();
    write_transcript_header(&mut out, session);
    let mut overview = document::session_overview(session);
    overview.apply_detail_settings_preserving_fold(settings, &BTreeMap::new());
    write_transcript_document(&mut out, &overview, 2);
    let access = session.access();
    let mut emitted = BTreeSet::new();
    for turn in access.turns() {
        write_transcript_turn(&mut out, &turn);
        for round in turn.rounds() {
            if emitted.insert(round.id().to_owned()) {
                write_transcript_round(&mut out, session, round, settings);
            }
        }
    }
    for round in access.rounds() {
        if emitted.insert(round.id().to_owned()) {
            write_transcript_round(&mut out, session, round, settings);
        }
    }
    if access.info().round_count == 0 {
        write_transcript_fallback(&mut out, session, settings);
    }
    out
}

/// Markdown for one activity's expanded semantic sections using the Detail
/// view's disclosure state. Per-activity library serialization stays complete.
#[allow(dead_code)]
pub(crate) fn activity_content_with_expansion(
    session: &Session,
    view: &SemanticActivity<'_>,
    expansion: &BTreeMap<String, bool>,
) -> String {
    activity_content_with_settings(session, view, &DetailSettings::default(), expansion)
}

pub(crate) fn activity_content_with_settings(
    session: &Session,
    view: &SemanticActivity<'_>,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> String {
    let mut document = document::content(session, view);
    document.apply_detail_settings(settings, expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, false);
    out
}

/// Markdown for the expanded semantic sections of an inference group. Collapsed
/// instruction and configuration sections stay exclusively available through
/// the metadata-expanded serialization and the Detail metadata view.
#[allow(dead_code)]
pub(crate) fn grouped_content(session: &Session, group: &InferenceGroup) -> Option<String> {
    grouped_content_with_expansion(session, group, &BTreeMap::new())
}

/// Markdown for the expanded semantic sections of an inference group using the
/// caller's per-view disclosure state.
pub(crate) fn grouped_content_with_expansion(
    session: &Session,
    group: &InferenceGroup,
    expansion: &BTreeMap<String, bool>,
) -> Option<String> {
    grouped_content_with_settings(session, group, &DetailSettings::default(), expansion)
}

pub(crate) fn grouped_content_with_settings(
    session: &Session,
    group: &InferenceGroup,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> Option<String> {
    session.resolved(&group.model)?;
    let mut document = document::inference(session, group);
    document.apply_detail_settings(settings, expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, false);
    Some(out)
}

/// Complete Markdown document for a grouped inference brick.
pub(crate) fn grouped_activity(session: &Session, group: &InferenceGroup) -> Option<String> {
    let access = SessionAccess::new(session);
    let activity = access.activity(&group.model)?;
    let view = activity.semantic();
    let mut out = String::new();
    heading(&mut out, 1, &document::presentation_label(session, &view));
    write_activity_metadata(&mut out, &access, activity, &view, true);
    heading(&mut out, 2, "Content");
    let document = document::inference(session, group);
    write_document(&mut out, &document, 3, true);
    heading(&mut out, 2, "Evidence");
    for occurrence in activity.details().iter().chain(
        activity
            .round()
            .into_iter()
            .flat_map(|round| &round.outputs),
    ) {
        write_occurrence_fields(&mut out, occurrence);
        out.push('\n');
    }
    for member in &group.members {
        push_line(
            &mut out,
            &format!(
                "- Membership: {} · {} · {} · line {}",
                match member.relation {
                    MemberRelation::Input => "Input",
                    MemberRelation::Output => "Output",
                },
                inline_code(&member.id),
                member.evidence.as_str(),
                member.line
            ),
        );
    }
    if !group.members.is_empty() {
        out.push('\n');
    }
    write_relationships(&mut out, &access, activity);
    Some(out)
}

/// Markdown for the explicit supplementary collection of evidence without
/// round ownership.
#[allow(dead_code)]
pub(crate) fn supplementary_content_with_expansion(
    session: &Session,
    expansion: &BTreeMap<String, bool>,
) -> String {
    supplementary_content_with_settings(session, &DetailSettings::default(), expansion)
}

pub(crate) fn supplementary_content_with_settings(
    session: &Session,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> String {
    session_content_with_settings(session, settings, expansion)
}

/// Markdown for the neutral session-level document and its supplementary
/// section. Folded content stays in ordinary Copy; hidden settings still remove it.
pub(crate) fn session_content_with_settings(
    session: &Session,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> String {
    let mut document = document::session_overview(session);
    let mut copy_expansion = expansion.clone();
    if let Some(key) = document.blocks.iter().find_map(|block| {
        (block.section_kind == Some(crate::detail_settings::SectionKind::Supplementary))
            .then(|| block.section_key.clone())
    }) {
        copy_expansion.insert(key, true);
    }
    document.apply_detail_settings(settings, &copy_expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, true);
    out
}

pub(crate) fn supplementary_document(session: &Session) -> String {
    let mut out = String::new();
    let access = SessionAccess::new(session);
    let info = access.info();
    heading(&mut out, 1, "Session");
    push_line(&mut out, &format!("- Source: {}", inline_code(info.source)));
    if let Some(id) = info.session_id {
        push_line(&mut out, &format!("- Session ID: {}", inline_code(id)));
    }
    if let Some(id) = info.thread_id {
        push_line(&mut out, &format!("- Thread ID: {}", inline_code(id)));
    }
    write_session_metadata(&mut out, info.metadata);
    push_line(&mut out, &format!("- Activities: {}", info.activity_count));
    push_line(&mut out, &format!("- Model rounds: {}", info.round_count));
    out.push('\n');
    let document = document::supplementary(session);
    write_document(&mut out, &document, 2, true);
    for (category, activity) in document::supplementary_activities(session) {
        let view = activity.semantic();
        push_line(
            &mut out,
            &format!(
                "- Supplementary: {} · {} · {}",
                category,
                inline_code(activity.id()),
                activity_id_label(activity, &view)
            ),
        );
        write_activity_metadata(&mut out, &access, activity, &view, false);
        if let Some(execution) = access
            .executions()
            .find(|execution| execution.id() == activity.id())
        {
            let unresolved = execution.unresolved_results();
            if !unresolved.is_empty() {
                heading(&mut out, 3, "Unresolved result · raw");
                for result in unresolved {
                    if let Some(value) = result.value() {
                        write_fenced(
                            &mut out,
                            &serde_json::to_string_pretty(value).unwrap_or_default(),
                            "json",
                        );
                    } else if let Some(text) = result.text() {
                        write_fenced(&mut out, text, "text");
                    }
                }
            }
        }
    }
    out
}

fn activity_id_label(activity: ActivityResource<'_>, _view: &SemanticActivity<'_>) -> &'static str {
    match activity.kind() {
        super::Kind::Instruction => "Harness Input",
        super::Kind::User => "User Input",
        super::Kind::Assistant => "Agent Feedback",
        super::Kind::Model => "Model inference",
        _ => "Activity",
    }
}

/// Markdown for the expanded Round Detail document using the caller's
/// disclosure state. Collapsed raw evidence remains in metadata serialization.
#[allow(dead_code)]
pub(crate) fn round_content_with_expansion(
    session: &Session,
    round: RoundResource<'_>,
    expansion: &BTreeMap<String, bool>,
) -> String {
    round_content_with_settings(session, round, &DetailSettings::default(), expansion)
}

pub(crate) fn round_content_with_settings(
    session: &Session,
    round: RoundResource<'_>,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> String {
    let mut document = document::round(session, &round);
    document.apply_detail_settings(settings, expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, false);
    out
}

/// Markdown for the concise Turn Detail document using the caller's
/// disclosure state. Child Round documents stay out of the Turn document.
pub(crate) fn turn_content_with_settings(
    session: &Session,
    turn: TurnResource<'_>,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> String {
    let mut document = document::turn(session, &turn);
    document.apply_detail_settings(settings, expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, false);
    out
}

/// Markdown for the concise Execution Detail document using the caller's
/// disclosure state.
pub(crate) fn execution_content_with_settings(
    session: &Session,
    execution: super::hierarchy::ExecutionResource<'_>,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> String {
    let mut document = document::execution(session, &execution);
    document.apply_detail_settings(settings, expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, false);
    out
}

/// Complete Markdown document for one Round, including collapsed evidence and
/// raw metadata, used by the Detail Metadata view and copy action.
pub(crate) fn round_document_activity(session: &Session, round: RoundResource<'_>) -> String {
    let access = SessionAccess::new(session);
    let model = round.model();
    let view = model.semantic();
    let mut out = String::new();
    heading(
        &mut out,
        1,
        &format!(
            "Round {:02} · {}",
            round.number(),
            document::presentation_label(session, &view)
        ),
    );
    push_line(
        &mut out,
        &format!("- Model ID: {}", inline_code(round.id())),
    );
    push_line(
        &mut out,
        &format!("- Activity ID: {}", inline_code(round.id())),
    );
    if let Some(turn) = round.turn() {
        push_line(&mut out, &format!("- Turn: {}", inline_code(turn)));
    }
    write_activity_metadata(&mut out, &access, model, &view, true);
    heading(&mut out, 2, "Content");
    let document = document::round(session, &round);
    write_document(&mut out, &document, 3, true);
    heading(&mut out, 2, "Round input content");
    let inputs: Vec<_> = round.inputs().collect();
    if inputs.is_empty() {
        push_line(&mut out, "(none)");
        out.push('\n');
    } else {
        for occurrence in inputs {
            heading(
                &mut out,
                3,
                &format!("Input {} · {}", occurrence.index() + 1, occurrence.role()),
            );
            write_occurrence_content(&mut out, &access, occurrence, 4);
        }
    }
    heading(&mut out, 2, "Evidence");
    for occurrence in round.inputs().chain(round.outputs()) {
        write_occurrence_fields(&mut out, occurrence.occurrence());
        out.push('\n');
    }
    for child in round.children() {
        match child {
            super::hierarchy::RoundChild::Execution(execution) => {
                let activity = execution.activity();
                let view = activity.semantic();
                heading(
                    &mut out,
                    3,
                    &format!(
                        "Execution · {}",
                        document::presentation_label(session, &view)
                    ),
                );
                write_activity_metadata(&mut out, &access, activity, &view, false);
                write_relationships(&mut out, &access, activity);
                for command in execution.commands() {
                    let command_view = command.semantic();
                    push_line(
                        &mut out,
                        &format!(
                            "- Command: {} · {}",
                            inline_code(command.id()),
                            command_view.presentation_label()
                        ),
                    );
                    write_activity_metadata(&mut out, &access, command, &command_view, false);
                    write_relationships(&mut out, &access, command);
                    heading(&mut out, 4, "Observed command content");
                    if !write_semantic_content(&mut out, session, &command_view, 5) {
                        push_line(&mut out, "No content recorded");
                    }
                }
                heading(&mut out, 4, "Original execution content");
                let execution_view = execution.semantic();
                if !write_semantic_content(&mut out, session, &execution_view, 5) {
                    push_line(&mut out, "No content recorded");
                }
                heading(&mut out, 4, "Original invocation · raw");
                if let Some(invocation) = execution.invocation() {
                    write_fenced(
                        &mut out,
                        &serde_json::to_string_pretty(invocation).unwrap_or_default(),
                        "json",
                    );
                } else {
                    push_line(&mut out, "Invocation content unavailable");
                }
                if let Some(wrapper) = execution.wrapper() {
                    if let Some(text) = wrapper.text() {
                        write_fenced(&mut out, text, "text");
                    }
                }
                if let Some(result) = execution.result() {
                    heading(&mut out, 4, "Execution result · raw");
                    write_fenced(
                        &mut out,
                        &serde_json::to_string_pretty(result).unwrap_or_default(),
                        "json",
                    );
                }
                let unresolved = execution.unresolved_results();
                if !unresolved.is_empty() {
                    heading(&mut out, 4, "Unresolved result · raw");
                    for result in unresolved {
                        if let Some(value) = result.value() {
                            write_fenced(
                                &mut out,
                                &serde_json::to_string_pretty(value).unwrap_or_default(),
                                "json",
                            );
                        } else if let Some(text) = result.text() {
                            write_fenced(&mut out, text, "text");
                        }
                    }
                }
            }
            super::hierarchy::RoundChild::Activity(activity) => {
                let view = activity.semantic();
                push_line(
                    &mut out,
                    &format!(
                        "- Standalone: {} · {:?}",
                        inline_code(activity.id()),
                        activity.kind()
                    ),
                );
                write_activity_metadata(&mut out, &access, activity, &view, false);
                write_relationships(&mut out, &access, activity);
            }
            _ => (),
        }
    }
    out
}

/// Markdown for the expanded semantic sections of one correlated Action brick.
#[allow(dead_code)]
pub(crate) fn action_content_with_expansion(
    session: &Session,
    group: &ActionGroup,
    expansion: &BTreeMap<String, bool>,
) -> Option<String> {
    action_content_with_settings(session, group, &DetailSettings::default(), expansion)
}

pub(crate) fn action_content_with_settings(
    session: &Session,
    group: &ActionGroup,
    settings: &DetailSettings,
    expansion: &BTreeMap<String, bool>,
) -> Option<String> {
    session.resolved(&group.tool)?;
    session.resolved(&group.command)?;
    let mut document = document::action(session, group);
    document.apply_detail_settings(settings, expansion);
    let mut out = String::new();
    write_document(&mut out, &document, 2, false);
    Some(out)
}

/// Complete Markdown document for one correlated Action brick.
pub(crate) fn action_activity(session: &Session, group: &ActionGroup) -> Option<String> {
    let access = SessionAccess::new(session);
    let tool = access.activity(&group.tool)?;
    let view = tool.semantic();
    let mut out = String::new();
    heading(&mut out, 1, &document::presentation_label(session, &view));
    write_activity_metadata(&mut out, &access, tool, &view, true);
    heading(&mut out, 2, "Content");
    let document = document::action(session, group);
    write_document(&mut out, &document, 3, true);
    heading(&mut out, 2, "Evidence");
    for occurrence in tool.details() {
        write_occurrence_fields(&mut out, occurrence);
        out.push('\n');
    }
    push_line(
        &mut out,
        &format!(
            "- Membership: Command · {} · {}",
            inline_code(&group.command),
            group.evidence.as_str()
        ),
    );
    out.push('\n');
    write_relationships(&mut out, &access, tool);
    if let Some(command) = access.activity(&group.command) {
        heading(&mut out, 2, "Observed command");
        let command_view = command.semantic();
        write_activity_metadata(&mut out, &access, command, &command_view, true);
        write_relationships(&mut out, &access, command);
    }
    Some(out)
}

fn action_export_body(session: &Session, group: &ActionGroup) -> Option<String> {
    let access = SessionAccess::new(session);
    let tool = access.activity(&group.tool)?;
    let view = tool.semantic();
    let mut out = String::new();
    write_activity_metadata(&mut out, &access, tool, &view, false);
    let document = document::action(session, group);
    write_document(&mut out, &document, 3, true);
    heading(&mut out, 3, "Evidence");
    for occurrence in tool.details() {
        write_occurrence_fields(&mut out, occurrence);
        out.push('\n');
    }
    push_line(
        &mut out,
        &format!(
            "- Membership: Command · {} · {}",
            inline_code(&group.command),
            group.evidence.as_str()
        ),
    );
    out.push('\n');
    write_relationships(&mut out, &access, tool);
    if let Some(command) = access.activity(&group.command) {
        heading(&mut out, 3, "Observed command");
        let command_view = command.semantic();
        write_activity_metadata(&mut out, &access, command, &command_view, false);
        write_relationships(&mut out, &access, command);
    }
    Some(out)
}

fn write_round(
    out: &mut String,
    access: &SessionAccess<'_>,
    round: RoundResource<'_>,
    level: usize,
) {
    let model = round.model();
    let view = model.semantic();
    let label = document::presentation_label(access.session(), &view);
    heading(
        out,
        level,
        &format!("Round {:02} · {}", round.number(), label),
    );
    push_line(out, &format!("- Model ID: {}", inline_code(round.id())));
    push_line(out, &format!("- Activity ID: {}", inline_code(round.id())));
    if let Some(turn) = round.turn() {
        push_line(out, &format!("- Turn: {}", inline_code(turn)));
    }
    if let Some(response) = round.response_id() {
        push_line(out, &format!("- Response ID: {}", inline_code(response)));
    }
    if let Some(window) = round.window() {
        push_line(out, &format!("- Window: {}", inline_code(window)));
    }
    if let Some(sampled) = round.sampled_through() {
        push_line(out, &format!("- Sampled through: {sampled}"));
    }
    push_line(
        out,
        &format!("- Tokens: {}", usage_text(round.usage().as_ref())),
    );
    for gap in round.gaps() {
        push_line(out, &format!("- Coverage: {}", one_line(gap)));
    }
    out.push('\n');

    heading(out, level + 1, "Inputs");
    let inputs: Vec<_> = round.inputs().collect();
    if inputs.is_empty() {
        push_line(out, "(none)");
        out.push('\n');
    } else {
        for occurrence in inputs {
            write_round_occurrence(out, access, occurrence, level + 2);
        }
    }

    heading(out, level + 1, "Outputs");
    let outputs: Vec<_> = round.outputs().collect();
    if outputs.is_empty() {
        push_line(out, "(none)");
        out.push('\n');
    } else {
        for occurrence in outputs {
            write_round_occurrence(out, access, occurrence, level + 2);
        }
    }
}

fn write_round_occurrence(
    out: &mut String,
    access: &SessionAccess<'_>,
    occurrence: ContextOccurrence<'_>,
    level: usize,
) {
    let position = occurrence.index() + 1;
    let side = match occurrence.direction() {
        ContextDirection::Input => "Input",
        ContextDirection::Output => "Output",
    };
    heading(
        out,
        level,
        &format!(
            "{side} {} · {} · {} · line {}",
            position,
            occurrence.role(),
            occurrence.evidence().as_str(),
            occurrence.line()
        ),
    );
    push_line(out, &format!("- Direction: {side}"));
    push_line(out, &format!("- Position: {position}"));
    let category = document::presentation_category(access.session(), &occurrence.semantic());
    push_line(out, &format!("- Category: {}", category.label()));
    if let Some(content_id) = occurrence.content_id() {
        push_line(out, &format!("- Content ID: {}", inline_code(content_id)));
    }
    if let Some(phase) = occurrence.phase() {
        push_line(out, &format!("- Phase: {}", inline_code(phase)));
    }
    if let Some(status) = occurrence.status() {
        push_line(out, &format!("- Status: {}", inline_code(status)));
    }
    if let Some(reference) = occurrence.reference() {
        push_line(out, &format!("- Reference: {}", inline_code(reference)));
    }
    write_retention_fields(out, occurrence);
    out.push('\n');
    write_occurrence_content(out, access, occurrence, level + 1);
}

fn write_occurrence_document(
    out: &mut String,
    access: &SessionAccess<'_>,
    occurrence: ContextOccurrence<'_>,
    level: usize,
    include_content_heading: bool,
) {
    let side = match occurrence.direction() {
        ContextDirection::Input => "Input",
        ContextDirection::Output => "Output",
    };
    heading(
        out,
        level,
        &format!(
            "Round {:02} · {side} {} · {}",
            occurrence.round_number(),
            occurrence.index() + 1,
            occurrence.role()
        ),
    );
    push_line(
        out,
        &format!("- Round ID: {}", inline_code(occurrence.round_id())),
    );
    push_line(out, &format!("- Round: {}", occurrence.round_number()));
    push_line(out, &format!("- Direction: {side}"));
    push_line(out, &format!("- Position: {}", occurrence.index() + 1));
    push_line(out, &format!("- Role: {}", inline_code(occurrence.role())));
    let category = document::presentation_category(access.session(), &occurrence.semantic());
    push_line(out, &format!("- Category: {}", category.label()));
    push_line(out, &format!("- Line: {}", occurrence.line()));
    push_line(
        out,
        &format!("- Evidence: {}", occurrence.evidence().as_str()),
    );
    if let Some(content_id) = occurrence.content_id() {
        push_line(out, &format!("- Content ID: {}", inline_code(content_id)));
    }
    if let Some(phase) = occurrence.phase() {
        push_line(out, &format!("- Phase: {}", inline_code(phase)));
    }
    if let Some(status) = occurrence.status() {
        push_line(out, &format!("- Status: {}", inline_code(status)));
    }
    if let Some(reference) = occurrence.reference() {
        push_line(out, &format!("- Reference: {}", inline_code(reference)));
    }
    write_retention_fields(out, occurrence);
    out.push('\n');
    if include_content_heading {
        heading(out, level + 1, "Content");
    }
    write_occurrence_content(out, access, occurrence, level + 1);
}

fn write_retention_fields(out: &mut String, occurrence: ContextOccurrence<'_>) {
    match occurrence.origin() {
        Some(origin) => push_line(out, &format!("- Origin: interval {:02}", origin + 1)),
        None => push_line(out, "- Origin: unknown"),
    }
    match occurrence.prior() {
        Some(first) if occurrence.evidence() == Evidence::Unavailable => push_line(
            out,
            &format!("- Retention: unavailable position also in round {first:02}"),
        ),
        Some(first) => push_line(
            out,
            &format!(
                "- Retention: retained · {} · also in round {first:02}",
                occurrence.evidence().as_str()
            ),
        ),
        None => push_line(out, "- Retention: prior retention unknown"),
    }
}

fn write_occurrence_content(
    out: &mut String,
    access: &SessionAccess<'_>,
    occurrence: ContextOccurrence<'_>,
    level: usize,
) {
    if occurrence.content().is_none() {
        push_line(out, "Content unavailable");
        out.push('\n');
        return;
    }
    let view = occurrence.semantic();
    if !write_semantic_content(out, access.session(), &view, level) {
        push_line(out, "No content recorded");
        out.push('\n');
    }
}
