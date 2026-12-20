//! Persistent Detail presentation settings.
//!
//! Settings are semantic: sections are identified by the shared section
//! category rather than by rendered heading text.

use std::collections::BTreeMap;

/// Semantic identity of a configurable Detail section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SectionKind {
    UserInput,
    Steering,
    HarnessInput,
    Thinking,
    Progress,
    Execution,
    ToolResult,
    FinalAnswer,
    NativeExpression,
    PreviousContext,
    Metadata,
}

impl SectionKind {
    pub(crate) const ALL: [Self; 11] = [
        Self::UserInput,
        Self::Steering,
        Self::HarnessInput,
        Self::Thinking,
        Self::Progress,
        Self::Execution,
        Self::ToolResult,
        Self::FinalAnswer,
        Self::NativeExpression,
        Self::PreviousContext,
        Self::Metadata,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::UserInput => "User Input",
            Self::Steering => "Steering",
            Self::HarnessInput => "Harness Input",
            Self::Thinking => "Thinking",
            Self::Progress => "Progress",
            Self::Execution => "Execution",
            Self::ToolResult => "Tool Result",
            Self::FinalAnswer => "Final Answer",
            Self::NativeExpression => "Native expressions",
            Self::PreviousContext => "Previous Context",
            Self::Metadata => "Metadata",
        }
    }

    pub(crate) fn config_name(self) -> &'static str {
        match self {
            Self::UserInput => "user_input",
            Self::Steering => "steering",
            Self::HarnessInput => "harness_input",
            Self::Thinking => "thinking",
            Self::Progress => "progress",
            Self::Execution => "execution",
            Self::ToolResult => "tool_result",
            Self::FinalAnswer => "final_answer",
            Self::NativeExpression => "native_expression",
            Self::PreviousContext => "previous_context",
            Self::Metadata => "metadata",
        }
    }

    pub(crate) fn from_config(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.config_name() == name)
    }

    /// Compact default shown by the settings popup. Documents with no explicit
    /// override keep their existing content-sensitive disclosure policy.
    pub(crate) fn default_state(self) -> SectionState {
        match self {
            Self::UserInput
            | Self::Steering
            | Self::Progress
            | Self::Execution
            | Self::FinalAnswer => SectionState::Open,
            Self::HarnessInput
            | Self::Thinking
            | Self::ToolResult
            | Self::NativeExpression
            | Self::PreviousContext => SectionState::Fold,
            Self::Metadata => SectionState::Hide,
        }
    }
}

/// Default presentation state of a supported Detail section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SectionState {
    Hide,
    Fold,
    Open,
}

impl SectionState {
    pub(crate) const ALL: [Self; 3] = [Self::Hide, Self::Fold, Self::Open];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Hide => "Hide",
            Self::Fold => "Fold",
            Self::Open => "Open",
        }
    }

    pub(crate) fn config_name(self) -> &'static str {
        match self {
            Self::Hide => "Hide",
            Self::Fold => "Fold",
            Self::Open => "Open",
        }
    }

    pub(crate) fn from_config(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|state| state.config_name().eq_ignore_ascii_case(value.trim()))
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Hide => Self::Fold,
            Self::Fold => Self::Open,
            Self::Open => Self::Hide,
        }
    }

    pub(crate) fn previous(self) -> Self {
        match self {
            Self::Hide => Self::Open,
            Self::Fold => Self::Hide,
            Self::Open => Self::Fold,
        }
    }
}

/// Actionable rows in the Detail settings popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailSettingAction {
    SummaryIdentity,
    SummaryDuration,
    SummaryTokens,
    SummaryResponseStatus,
    Section(SectionKind),
    ExecutionStatus,
    ExecutionExitCode,
    ExecutionDuration,
    ExecutionYieldedSession,
    ExecutionNativeProcess,
    ResetDefaults,
    OriginalEvidence,
    CopyMetadata,
    /// Direct option cell selection, not part of keyboard row order.
    SetSection(SectionKind, SectionState),
}

impl DetailSettingAction {
    pub(crate) const ALL: [Self; 23] = [
        Self::SummaryIdentity,
        Self::SummaryDuration,
        Self::SummaryTokens,
        Self::SummaryResponseStatus,
        Self::Section(SectionKind::UserInput),
        Self::Section(SectionKind::Steering),
        Self::Section(SectionKind::HarnessInput),
        Self::Section(SectionKind::Thinking),
        Self::Section(SectionKind::Progress),
        Self::Section(SectionKind::Execution),
        Self::Section(SectionKind::ToolResult),
        Self::Section(SectionKind::FinalAnswer),
        Self::Section(SectionKind::NativeExpression),
        Self::Section(SectionKind::PreviousContext),
        Self::Section(SectionKind::Metadata),
        Self::ExecutionStatus,
        Self::ExecutionExitCode,
        Self::ExecutionDuration,
        Self::ExecutionYieldedSession,
        Self::ExecutionNativeProcess,
        Self::ResetDefaults,
        Self::OriginalEvidence,
        Self::CopyMetadata,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::SummaryIdentity => "Turn/round identity",
            Self::SummaryDuration => "Duration",
            Self::SummaryTokens => "Token usage",
            Self::SummaryResponseStatus => "Response status",
            Self::Section(kind) => kind.label(),
            Self::ExecutionStatus => "Execution status",
            Self::ExecutionExitCode => "Exit code",
            Self::ExecutionDuration => "Duration",
            Self::ExecutionYieldedSession => "Yielded session",
            Self::ExecutionNativeProcess => "Native process identity",
            Self::ResetDefaults => "Reset defaults",
            Self::OriginalEvidence => "View original evidence",
            Self::CopyMetadata => "Copy metadata",
            Self::SetSection(kind, _) => kind.label(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DetailSettings {
    pub summary_identity: bool,
    pub summary_duration: bool,
    pub summary_tokens: bool,
    pub summary_response_status: bool,
    pub execution_status: bool,
    pub execution_exit_code: bool,
    pub execution_duration: bool,
    pub execution_yielded_session: bool,
    pub execution_native_process: bool,
    /// Explicit persisted section overrides. Absence preserves the compact
    /// content-sensitive default produced by the semantic document.
    sections: BTreeMap<SectionKind, SectionState>,
}

impl Default for DetailSettings {
    fn default() -> Self {
        Self {
            summary_identity: true,
            summary_duration: true,
            summary_tokens: true,
            summary_response_status: false,
            execution_status: true,
            execution_exit_code: true,
            execution_duration: true,
            execution_yielded_session: true,
            execution_native_process: true,
            sections: BTreeMap::new(),
        }
    }
}

impl DetailSettings {
    pub(crate) fn state(&self, kind: SectionKind) -> SectionState {
        self.sections
            .get(&kind)
            .copied()
            .unwrap_or_else(|| kind.default_state())
    }

    pub(crate) fn explicit_state(&self, kind: SectionKind) -> Option<SectionState> {
        self.sections.get(&kind).copied()
    }

    pub(crate) fn set_section(&mut self, kind: SectionKind, state: SectionState) {
        self.sections.insert(kind, state);
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn toggle_bool(&mut self, action: DetailSettingAction) -> bool {
        match action {
            DetailSettingAction::SummaryIdentity => self.summary_identity = !self.summary_identity,
            DetailSettingAction::SummaryDuration => self.summary_duration = !self.summary_duration,
            DetailSettingAction::SummaryTokens => self.summary_tokens = !self.summary_tokens,
            DetailSettingAction::SummaryResponseStatus => {
                self.summary_response_status = !self.summary_response_status
            }
            DetailSettingAction::ExecutionStatus => self.execution_status = !self.execution_status,
            DetailSettingAction::ExecutionExitCode => {
                self.execution_exit_code = !self.execution_exit_code
            }
            DetailSettingAction::ExecutionDuration => {
                self.execution_duration = !self.execution_duration
            }
            DetailSettingAction::ExecutionYieldedSession => {
                self.execution_yielded_session = !self.execution_yielded_session
            }
            DetailSettingAction::ExecutionNativeProcess => {
                self.execution_native_process = !self.execution_native_process
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn cycle_section(&mut self, kind: SectionKind, forward: bool) {
        let current = self.state(kind);
        let next = if forward {
            current.next()
        } else {
            current.previous()
        };
        self.set_section(kind, next);
    }

    pub(crate) fn action_value(&self, action: DetailSettingAction) -> String {
        match action {
            DetailSettingAction::SummaryIdentity => on_off(self.summary_identity),
            DetailSettingAction::SummaryDuration => on_off(self.summary_duration),
            DetailSettingAction::SummaryTokens => on_off(self.summary_tokens),
            DetailSettingAction::SummaryResponseStatus => on_off(self.summary_response_status),
            DetailSettingAction::Section(kind) => self.state(kind).label().to_owned(),
            DetailSettingAction::ExecutionStatus => on_off(self.execution_status),
            DetailSettingAction::ExecutionExitCode => on_off(self.execution_exit_code),
            DetailSettingAction::ExecutionDuration => on_off(self.execution_duration),
            DetailSettingAction::ExecutionYieldedSession => on_off(self.execution_yielded_session),
            DetailSettingAction::ExecutionNativeProcess => on_off(self.execution_native_process),
            DetailSettingAction::ResetDefaults
            | DetailSettingAction::OriginalEvidence
            | DetailSettingAction::CopyMetadata => String::new(),
            DetailSettingAction::SetSection(_, state) => state.label().to_owned(),
        }
    }

    /// Activate an action. Reset, evidence and metadata copy are handled by App
    /// because they operate on the Detail pane or clipboard.
    pub(crate) fn activate(&mut self, action: DetailSettingAction) -> bool {
        match action {
            DetailSettingAction::Section(kind) => {
                self.cycle_section(kind, true);
                true
            }
            DetailSettingAction::SetSection(kind, state) => {
                self.set_section(kind, state);
                true
            }
            _ => self.toggle_bool(action),
        }
    }

    pub(crate) fn append_preferences(&self, out: &mut String) {
        use std::fmt::Write;
        let _ = writeln!(out, "detail.identity={}", self.summary_identity);
        let _ = writeln!(out, "detail.duration={}", self.summary_duration);
        let _ = writeln!(out, "detail.tokens={}", self.summary_tokens);
        let _ = writeln!(
            out,
            "detail.response_status={}",
            self.summary_response_status
        );
        let _ = writeln!(out, "detail.execution_status={}", self.execution_status);
        let _ = writeln!(
            out,
            "detail.execution_exit_code={}",
            self.execution_exit_code
        );
        let _ = writeln!(out, "detail.execution_duration={}", self.execution_duration);
        let _ = writeln!(
            out,
            "detail.execution_yielded_session={}",
            self.execution_yielded_session
        );
        let _ = writeln!(
            out,
            "detail.execution_native_process={}",
            self.execution_native_process
        );
        for (kind, state) in &self.sections {
            let _ = writeln!(
                out,
                "detail.section.{}={}",
                kind.config_name(),
                state.config_name()
            );
        }
    }

    /// Parse one `key=value` appearance line. Returns whether it belonged to
    /// Detail settings. Unknown or malformed entries leave defaults untouched.
    pub(crate) fn restore_line(&mut self, key: &str, value: &str) -> bool {
        let key = key.trim();
        let value = value.trim();
        match key {
            "detail.identity" => {
                self.summary_identity = value.parse().unwrap_or(self.summary_identity)
            }
            "detail.duration" => {
                self.summary_duration = value.parse().unwrap_or(self.summary_duration)
            }
            "detail.tokens" => self.summary_tokens = value.parse().unwrap_or(self.summary_tokens),
            "detail.response_status" => {
                self.summary_response_status = value.parse().unwrap_or(self.summary_response_status)
            }
            "detail.execution_status" => {
                self.execution_status = value.parse().unwrap_or(self.execution_status)
            }
            "detail.execution_exit_code" => {
                self.execution_exit_code = value.parse().unwrap_or(self.execution_exit_code)
            }
            "detail.execution_duration" => {
                self.execution_duration = value.parse().unwrap_or(self.execution_duration)
            }
            "detail.execution_yielded_session" => {
                self.execution_yielded_session =
                    value.parse().unwrap_or(self.execution_yielded_session)
            }
            "detail.execution_native_process" => {
                self.execution_native_process =
                    value.parse().unwrap_or(self.execution_native_process)
            }
            _ => {
                let Some(name) = key.strip_prefix("detail.section.") else {
                    return false;
                };
                let Some(kind) = SectionKind::from_config(name) else {
                    return true;
                };
                if let Some(state) = SectionState::from_config(value) {
                    self.sections.insert(kind, state);
                }
                return true;
            }
        }
        true
    }
}

fn on_off(value: bool) -> String {
    if value {
        "On".into()
    } else {
        "Off".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_reset() {
        let mut settings = DetailSettings::default();
        assert_eq!(settings.state(SectionKind::Metadata), SectionState::Hide);
        assert!(!settings.summary_response_status);
        assert!(settings.execution_native_process);
        settings.summary_identity = false;
        settings.execution_status = false;
        settings.set_section(SectionKind::UserInput, SectionState::Hide);
        settings.set_section(SectionKind::ToolResult, SectionState::Open);
        let mut out = String::new();
        settings.append_preferences(&mut out);
        let mut restored = DetailSettings::default();
        for (key, value) in out.lines().filter_map(|line| line.split_once('=')) {
            assert!(restored.restore_line(key, value));
        }
        assert_eq!(restored, settings);
        restored.reset();
        assert_eq!(restored, DetailSettings::default());
        assert_eq!(restored.state(SectionKind::UserInput), SectionState::Open);
        assert_eq!(restored.explicit_state(SectionKind::UserInput), None);
    }
}
