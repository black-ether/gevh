//! Presentation-independent Markdown serialization of authoritative session data.
//!
//! The serializer reads semantic activities, occurrences and evidence directly.
//! It never inspects rendered terminal cells, viewport state or Detail filters.

use super::access::{
    ActivityResource, ContextDirection, ContextOccurrence, Diagnostic, RoundResource, SessionAccess,
};
use super::semantic::{
    self, Command, Content, Data, Generic, Message, Model, Operation, Part, ResponseTiming, Role,
    SemanticActivity, Tool,
};
use super::{
    Evidence, Link, Observation, Occurrence, Session, SessionMetadata, SessionRepository,
    SessionTitle,
};
use serde_json::Value;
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
        if !write_semantic_content(&mut out, &view, 2) {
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

        if !self.access.session().records.is_empty() {
            heading(&mut out, 2, "Session records");
            for record in &self.access.session().records {
                write_observation(&mut out, record);
            }
            out.push('\n');
        }

        for (index, activity) in self.access.activities().enumerate() {
            let view = activity.semantic();
            heading(
                &mut out,
                2,
                &format!("Activity {} · {}", index + 1, one_line(view.label)),
            );
            write_activity_body(&mut out, &self.access, activity, &view, 2, false);
        }
        out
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
            write_round(&mut out, round, 2);
        }
        out
    }

    /// Markdown for one round and its ordered inputs and outputs.
    pub fn context_round(&self, id: &str) -> Option<String> {
        let round = self.access.round(id)?;
        let mut out = String::new();
        write_round(&mut out, round, 1);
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
        write_occurrence_document(&mut out, occurrence, 1, true);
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
        write_occurrence_content(&mut out, occurrence, 2);
        Some(out)
    }
}

fn heading(out: &mut String, level: usize, title: &str) {
    let level = level.clamp(1, 6);
    out.push_str(&"#".repeat(level));
    out.push(' ');
    out.push_str(&one_line(title));
    out.push_str("\n\n");
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn push_line(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

fn write_text_block(out: &mut String, text: &str) {
    out.push_str(text);
    if !text.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
}

fn inline_code(text: &str) -> String {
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

fn write_fenced(out: &mut String, content: &str, language: &str) {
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

fn observed(t: time::OffsetDateTime, date: bool) -> String {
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

fn role_name(role: Role) -> &'static str {
    match role {
        Role::BaseInstructions => "base instructions",
        Role::System => "system",
        Role::Developer => "developer",
        Role::User => "user",
        Role::Commentary => "commentary",
        Role::FinalAnswer => "final answer",
        Role::Assistant => "assistant",
        Role::Other => "message",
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

fn write_observation(out: &mut String, observation: &Observation) {
    push_line(
        out,
        &format!(
            "- Line {} · {}",
            observation.line,
            inline_code(&observation.event)
        ),
    );
    if let Some(ordinal) = observation.ordinal {
        push_line(out, &format!("  - Ordinal: {ordinal}"));
    }
    if let Some(observed_at) = &observation.observed_at {
        push_line(
            out,
            &format!("  - Observed at: {}", inline_code(observed_at)),
        );
    }
    if let Some(duration) = observation.duration_ms {
        push_line(out, &format!("  - Duration: {duration} ms"));
    }
    for (key, value) in &observation.native {
        if !value.is_null() {
            let value = value.to_string();
            push_line(
                out,
                &format!("  - {}: {}", inline_code(key), inline_code(&value)),
            );
        }
    }
}

fn write_activity(
    out: &mut String,
    access: &SessionAccess<'_>,
    activity: ActivityResource<'_>,
    level: usize,
    include_session_diagnostics: bool,
) {
    let view = activity.semantic();
    heading(out, level, view.label);
    write_activity_body(
        out,
        access,
        activity,
        &view,
        level,
        include_session_diagnostics,
    );
}

fn write_activity_body(
    out: &mut String,
    access: &SessionAccess<'_>,
    activity: ActivityResource<'_>,
    view: &SemanticActivity<'_>,
    level: usize,
    include_session_diagnostics: bool,
) {
    push_line(
        out,
        &format!("- Activity ID: {}", inline_code(activity.id())),
    );
    push_line(out, &format!("- Kind: {:?}", activity.kind()));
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
    if let Content::Model(model) = &view.content {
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
    for gap in activity.gaps() {
        push_line(out, &format!("- Gap: {}", one_line(gap)));
    }
    if let Some(round) = activity.round() {
        for gap in &round.gaps {
            push_line(out, &format!("- Round coverage: {}", one_line(gap)));
        }
    }
    out.push('\n');

    let content = write_semantic_content(out, view, level + 1);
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
    write_records(out, activity, level + 2);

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
    for child in access.session().execution_order() {
        for (parent, evidence) in child.links.iter().filter_map(|link| match link {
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
                        child.kind,
                        inline_code(&child.id),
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

fn write_records(out: &mut String, activity: ActivityResource<'_>, level: usize) {
    if !activity.records().is_empty() {
        heading(out, level, "Records");
        for record in activity.records() {
            write_observation(out, record);
        }
        out.push('\n');
    }
    for record in activity.records() {
        if let Some(raw) = activity.raw_record(record.line) {
            heading(
                out,
                level + 1,
                &format!("Raw record · line {}", record.line),
            );
            let pretty = serde_json::to_string_pretty(raw).unwrap_or_else(|_| raw.to_string());
            write_fenced(out, &pretty, "json");
        }
    }
}

fn write_semantic_content(out: &mut String, view: &SemanticActivity<'_>, level: usize) -> bool {
    match &view.content {
        Content::Message(message) => {
            write_message_body(out, message);
            true
        }
        Content::Model(model) => write_model_content(out, model, level),
        Content::Tool(tool) => write_tool_content(out, tool, level, true),
        Content::Shell(shell) => write_shell_content(out, shell, level),
        Content::Files(files) => write_files_content(out, files, level),
        Content::Generic(generic) => write_generic_content(out, generic, level),
    }
}

fn write_message_body(out: &mut String, message: &Message<'_>) {
    let Some(parts) = &message.body.parts else {
        push_line(out, "Content unavailable");
        out.push('\n');
        return;
    };
    if parts.iter().all(|part| part.is_empty()) {
        push_line(out, "(empty)");
        out.push('\n');
        return;
    }
    let text = parts.join("\n");
    write_text_block(out, &text);
}

fn write_message_section(out: &mut String, message: &Message<'_>, level: usize, title: &str) {
    heading(out, level, title);
    push_line(
        out,
        &format!(
            "- Evidence: {} · line {}",
            message.body.evidence.as_str(),
            message.body.line
        ),
    );
    if let Some(content_id) = message.body.content_id {
        push_line(out, &format!("- Content ID: {}", inline_code(content_id)));
    }
    out.push('\n');
    write_message_body(out, message);
}

fn write_model_content(out: &mut String, model: &Model<'_>, level: usize) -> bool {
    let mut wrote = false;
    if !model.inputs.is_empty() {
        heading(out, level, "Inputs");
        for (index, message) in model.inputs.iter().enumerate() {
            write_message_section(
                out,
                message,
                level + 1,
                &format!("Input {} · {}", index + 1, role_name(message.role)),
            );
        }
        wrote = true;
    }
    if !model.reasoning.is_empty() {
        heading(out, level, "Reasoning");
        for (index, reasoning) in model.reasoning.iter().enumerate() {
            heading(
                out,
                level + 1,
                &format!(
                    "Reasoning {} · {} · line {}",
                    index + 1,
                    reasoning.evidence.as_str(),
                    reasoning.line
                ),
            );
            match &reasoning.parts {
                Some(parts) if parts.iter().all(|part| part.is_empty()) => {
                    push_line(out, "(empty)");
                    out.push('\n');
                }
                Some(parts) => write_text_block(out, &parts.join("\n")),
                None => {
                    push_line(out, "Reasoning text unavailable from the source");
                    out.push('\n');
                }
            }
        }
        wrote = true;
    }
    if !model.outputs.is_empty() {
        heading(out, level, "Outputs");
        for (index, message) in model.outputs.iter().enumerate() {
            let title = match message.role {
                Role::Commentary => "Commentary",
                Role::FinalAnswer => "Final answer",
                Role::Assistant => "Assistant response",
                _ => "Model output",
            };
            write_message_section(
                out,
                message,
                level + 1,
                &format!("Output {} · {title}", index + 1),
            );
        }
        wrote = true;
    }
    wrote
}

fn write_data(out: &mut String, data: &Data<'_>) {
    match data {
        Data::Text(text) => {
            if text.is_empty() {
                push_line(out, "(empty)");
                out.push('\n');
            } else {
                write_fenced(out, text, "text");
            }
        }
        Data::Object(fields) if !fields.is_empty() => {
            for (key, value) in fields {
                match value {
                    Data::Text(text) if !text.contains('\n') => {
                        push_line(out, &format!("- {}: {}", inline_code(key), text));
                    }
                    Data::Bool(value) => {
                        push_line(out, &format!("- {}: {value}", inline_code(key)));
                    }
                    Data::Number(value) => {
                        push_line(out, &format!("- {}: {value}", inline_code(key)));
                    }
                    Data::Null => {
                        push_line(out, &format!("- {}: null", inline_code(key)));
                    }
                    Data::Text(text) => {
                        push_line(out, &format!("- {}:", inline_code(key)));
                        out.push('\n');
                        write_fenced(out, text, "text");
                    }
                    other => {
                        push_line(out, &format!("- {}:", inline_code(key)));
                        out.push('\n');
                        let json = serde_json::to_string_pretty(other).unwrap_or_default();
                        write_fenced(out, &json, "json");
                    }
                }
            }
            out.push('\n');
        }
        other => {
            let json = serde_json::to_string_pretty(other).unwrap_or_default();
            write_fenced(out, &json, "json");
        }
    }
}

fn write_tool_content(out: &mut String, tool: &Tool<'_>, level: usize, metadata: bool) -> bool {
    let mut wrote = false;
    for (index, call) in tool.calls.iter().enumerate() {
        wrote = true;
        let title = if tool.calls.len() == 1 {
            "Input".to_string()
        } else {
            format!("Input {}", index + 1)
        };
        heading(out, level, &title);
        if let Some(status) = call.status {
            push_line(out, &format!("- Status: {}", inline_code(status)));
        }
        if let Some(arguments) = &call.arguments {
            out.push('\n');
            write_data(out, arguments);
        } else if metadata {
            push_line(out, "- Arguments not recorded");
            out.push('\n');
        }
    }
    for (index, result) in tool.results.iter().enumerate() {
        wrote = true;
        let title = if tool.results.len() == 1 {
            "Result".to_string()
        } else {
            format!("Result {}", index + 1)
        };
        heading(out, level, &title);
        if let Some(wrapper) = &result.wrapper {
            let outcome = match wrapper.status {
                semantic::Status::Completed => "completed",
                _ => "failed",
            };
            push_line(
                out,
                &format!(
                    "- Script {outcome} · {} · {}",
                    elapsed(wrapper.duration),
                    wrapper.evidence.as_str()
                ),
            );
        }
        out.push('\n');
        match &result.parts {
            Some(parts) => {
                if !write_parts(out, parts, level + 1) {
                    push_line(out, "(empty)");
                    out.push('\n');
                }
            }
            None => {
                push_line(out, "Content unavailable");
                out.push('\n');
            }
        }
    }
    if let Some(duration) = tool.call_to_result {
        if metadata {
            push_line(out, &format!("- Call to result: ≈{}", elapsed(duration)));
            out.push('\n');
        }
    }
    wrote
}

fn command_text(command: &Command<'_>) -> String {
    match command {
        Command::Line(line) => (*line).to_owned(),
        Command::Argv(args) => args
            .iter()
            .map(|arg| {
                if arg.is_empty() || arg.contains(char::is_whitespace) || arg.contains('"') {
                    format!("{arg:?}")
                } else {
                    (*arg).to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn write_shell_content(out: &mut String, shell: &super::semantic::Shell<'_>, level: usize) -> bool {
    let mut wrote = false;
    if shell.command.is_some() || shell.script.is_some() {
        heading(out, level, "Command");
        let text = shell
            .script
            .map(str::to_owned)
            .or_else(|| shell.command.as_ref().map(command_text))
            .unwrap_or_default();
        write_fenced(out, &text, "");
        wrote = true;
    }
    if let Some(name) = shell.shell {
        push_line(out, &format!("- Shell: {}", inline_code(name)));
    }
    if let Some(cwd) = shell.cwd {
        push_line(out, &format!("- Working directory: {}", inline_code(cwd)));
    }
    for path in &shell.paths {
        push_line(out, &format!("- Path: {}", inline_code(path)));
    }
    if let Some(exit_code) = shell.exit_code {
        push_line(out, &format!("- Exit code: {exit_code}"));
    }
    if shell.shell.is_some()
        || shell.cwd.is_some()
        || !shell.paths.is_empty()
        || shell.exit_code.is_some()
    {
        out.push('\n');
    }
    if let Some(output) = &shell.output {
        heading(out, level, "Output");
        if !write_parts(out, output, level + 1) {
            push_line(out, "(empty)");
            out.push('\n');
        }
        wrote = true;
    }
    wrote
}

fn operation_name(operation: &Option<Operation<'_>>) -> String {
    match operation {
        Some(Operation::Add) => "Add".into(),
        Some(Operation::Update) => "Update".into(),
        Some(Operation::Delete) => "Delete".into(),
        Some(Operation::Move) => "Move".into(),
        Some(Operation::Other(name)) => one_line(name),
        None => "File change".into(),
    }
}

fn write_files_content(out: &mut String, files: &super::semantic::Files<'_>, level: usize) -> bool {
    let mut wrote = false;
    if let Some(changes) = &files.changes {
        wrote = true;
        if changes.is_empty() {
            push_line(out, "No file changes");
            out.push('\n');
        }
        for change in changes {
            heading(out, level, &operation_name(&change.operation));
            push_line(out, &format!("- Path: {}", inline_code(change.path)));
            if let Some(destination) = change.destination {
                push_line(out, &format!("- Destination: {}", inline_code(destination)));
            }
            if let Some(diff) = change.diff {
                write_fenced(out, diff, "diff");
            }
            if let Some(content) = change.content {
                write_fenced(out, content, "text");
            }
            out.push('\n');
        }
    }
    for (title, value) in [("Output", files.stdout), ("Error output", files.stderr)] {
        if let Some(text) = value {
            heading(out, level, title);
            write_fenced(out, text, "text");
            wrote = true;
        }
    }
    wrote
}

fn write_generic_content(out: &mut String, generic: &Generic<'_>, level: usize) -> bool {
    match generic {
        Generic::Retrieval { query, result } => {
            let mut wrote = false;
            if let Some(query) = query {
                heading(out, level, "Query");
                write_text_block(out, query);
                wrote = true;
            }
            if let Some(result) = result {
                heading(out, level, "Result");
                match &result.parts {
                    Some(parts) if parts.iter().all(|part| part.is_empty()) => {
                        push_line(out, "(empty)");
                        out.push('\n');
                    }
                    Some(parts) => write_text_block(out, &parts.join("\n")),
                    None => {
                        push_line(out, "Content unavailable");
                        out.push('\n');
                    }
                }
                wrote = true;
            }
            wrote
        }
        Generic::Compaction {
            previous_window,
            window,
        } => {
            let mut wrote = false;
            if let Some(previous) = previous_window {
                push_line(
                    out,
                    &format!("- Previous window: {}", inline_code(previous)),
                );
                wrote = true;
            }
            if let Some(window) = window {
                push_line(out, &format!("- Window: {}", inline_code(window)));
                wrote = true;
            }
            if wrote {
                out.push('\n');
            }
            wrote
        }
        Generic::Child { thread } => {
            if let Some(thread) = thread {
                push_line(out, &format!("- Thread: {}", inline_code(thread)));
                out.push('\n');
                true
            } else {
                false
            }
        }
    }
}

fn write_parts(out: &mut String, parts: &[Part<'_>], level: usize) -> bool {
    let mut wrote = false;
    let mut number = 0usize;
    for part in parts {
        wrote = true;
        match part {
            Part::Text(text) => {
                if text.is_empty() {
                    push_line(out, "(empty)");
                    out.push('\n');
                } else {
                    write_fenced(out, text, "text");
                }
            }
            Part::Other(data) => write_data(out, data),
            Part::Command(chunk) => {
                number += 1;
                if number > 1 {
                    heading(out, level, &format!("Execution {number}"));
                } else if level > 1 {
                    push_line(out, &format!("- Execution {number}"));
                }
                let mut metrics = Vec::new();
                if let Some(code) = chunk.exit_code {
                    metrics.push(format!("exit {code}"));
                }
                if let Some(duration) = chunk.duration() {
                    metrics.push(elapsed(duration));
                }
                if let Some(tokens) = chunk.original_token_count {
                    metrics.push(format!("{tokens} original tokens"));
                }
                metrics.push(chunk.evidence.as_str().to_string());
                push_line(out, &format!("- {}", metrics.join(" · ")));
                if let Some(id) = &chunk.chunk_id {
                    push_line(out, &format!("- Chunk: {}", inline_code(id)));
                }
                if let Some(id) = chunk.session_id {
                    push_line(out, &format!("- Session: {id}"));
                }
                out.push('\n');
                write_fenced(out, &chunk.output, "text");
            }
        }
    }
    wrote
}

fn write_round(out: &mut String, round: RoundResource<'_>, level: usize) {
    let model = round.model();
    let view = model.semantic();
    heading(
        out,
        level,
        &format!("Round {:02} · {}", round.number(), view.label),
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
            write_round_occurrence(out, occurrence, level + 2);
        }
    }

    heading(out, level + 1, "Outputs");
    let outputs: Vec<_> = round.outputs().collect();
    if outputs.is_empty() {
        push_line(out, "(none)");
        out.push('\n');
    } else {
        for occurrence in outputs {
            write_round_occurrence(out, occurrence, level + 2);
        }
    }
}

fn write_round_occurrence(out: &mut String, occurrence: ContextOccurrence<'_>, level: usize) {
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
    write_occurrence_content(out, occurrence, level + 1);
}

fn write_occurrence_document(
    out: &mut String,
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
    write_occurrence_content(out, occurrence, level + 1);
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

fn write_occurrence_content(out: &mut String, occurrence: ContextOccurrence<'_>, level: usize) {
    let Some(value) = occurrence.content() else {
        push_line(out, "Content unavailable");
        out.push('\n');
        return;
    };
    let view = occurrence.semantic();
    match view.content {
        Content::Message(message) => {
            if message.body.parts.is_some() {
                write_message_body(out, &message);
            } else {
                let pretty =
                    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
                write_fenced(out, &pretty, "json");
            }
        }
        Content::Tool(tool) => {
            if !write_tool_content(out, &tool, level, false) {
                push_line(out, "No content recorded");
                out.push('\n');
            }
        }
        _ => {
            if !write_semantic_content(out, &view, level) {
                push_line(out, "No content recorded");
                out.push('\n');
            }
        }
    }
}
