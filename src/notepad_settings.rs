//! Persistent Notepad presentation settings shared across notes.

/// Actionable rows in the compact Notepad settings popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotepadSettingAction {
    LineNumbers,
}

impl NotepadSettingAction {
    pub(crate) const ALL: [Self; 1] = [Self::LineNumbers];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LineNumbers => "Line numbers",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotepadSettings {
    pub line_numbers: bool,
}

impl Default for NotepadSettings {
    fn default() -> Self {
        Self { line_numbers: true }
    }
}

impl NotepadSettings {
    pub(crate) fn action_value(&self, action: NotepadSettingAction) -> String {
        match action {
            NotepadSettingAction::LineNumbers => on_off(self.line_numbers),
        }
    }

    pub(crate) fn activate(&mut self, action: NotepadSettingAction) {
        match action {
            NotepadSettingAction::LineNumbers => self.line_numbers = !self.line_numbers,
        }
    }

    pub(crate) fn append_preferences(&self, out: &mut String) {
        use std::fmt::Write;
        let _ = writeln!(out, "notepad.line_numbers={}", self.line_numbers);
    }

    /// Parse one `key=value` appearance line. Returns whether it belonged to
    /// Notepad settings. Unknown or malformed entries leave defaults untouched.
    pub(crate) fn restore_line(&mut self, key: &str, value: &str) -> bool {
        if key.trim() != "notepad.line_numbers" {
            return false;
        }
        self.line_numbers = value.trim().parse().unwrap_or(self.line_numbers);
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
    fn settings_default_and_round_trip() {
        let mut settings = NotepadSettings::default();
        assert!(settings.line_numbers);
        assert_eq!(
            settings.action_value(NotepadSettingAction::LineNumbers),
            "On"
        );
        settings.activate(NotepadSettingAction::LineNumbers);
        assert!(!settings.line_numbers);
        let mut out = String::new();
        settings.append_preferences(&mut out);
        let mut restored = NotepadSettings::default();
        for (key, value) in out.lines().filter_map(|line| line.split_once('=')) {
            assert!(restored.restore_line(key, value));
        }
        assert_eq!(restored, settings);
        assert!(!NotepadSettings::default().restore_line("detail.flow", "true"));
        assert!(NotepadSettings::default().restore_line("notepad.line_numbers", "invalid"));
    }
}
