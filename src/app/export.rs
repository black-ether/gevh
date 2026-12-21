//! Session Markdown export paths shared by the TUI prompt and CLI.
//!
//! Serialization happens only when an export is requested. The session is
//! resolved through the workspace and written with create-new semantics so an
//! existing file is never overwritten silently. Transcript export uses one
//! complete installed snapshot independently of playback position and Detail
//! pane disclosure state; evidence export remains the comprehensive
//! chronological serialization.

use super::*;
use crate::export::SessionExportKind;
use std::path::PathBuf;

#[cfg(test)]
pub(crate) use crate::export::sanitize_export_filename;

impl App {
    /// Default evidence export filename, preserving the existing filename.
    #[allow(dead_code)]
    pub(crate) fn default_export_filename(&self, session: SessionId) -> Option<String> {
        self.default_export_filename_kind(session, SessionExportKind::Evidence)
    }

    /// Default export filename for one export kind derived from the session
    /// title when established, else its native identity, else workspace id.
    pub(crate) fn default_export_filename_kind(
        &self,
        session: SessionId,
        kind: SessionExportKind,
    ) -> Option<String> {
        let summary = self.ws.session_summary(session)?;
        let fallback = format!("session-{}", summary.id);
        Some(crate::export::default_export_filename(
            &summary.harness,
            &summary.title,
            summary.native_id.as_deref(),
            Some(&fallback),
            kind,
        ))
    }

    /// Open the export path prompt for the Session view displayed in `pane`.
    /// Kept as the Complete evidence action for existing callers.
    #[allow(dead_code)]
    pub(crate) fn open_export_prompt(&mut self, pane: crate::bsp::PaneId) -> bool {
        self.open_export_prompt_kind(pane, SessionExportKind::Evidence)
    }

    /// Open the export path prompt for one explicit export kind.
    pub(crate) fn open_export_prompt_kind(
        &mut self,
        pane: crate::bsp::PaneId,
        kind: SessionExportKind,
    ) -> bool {
        let session = self
            .session_view(pane)
            .and_then(|view| self.win.views.get(view).session);
        let Some(session) = session else {
            self.feedback = Some("Export unavailable · no session selected".into());
            return false;
        };
        if self.ws.session_access(session).is_none() {
            self.feedback = Some("Export unavailable · no recorded session".into());
            return false;
        }
        let filename = self
            .default_export_filename_kind(session, kind)
            .unwrap_or_else(|| "session.md".into());
        self.export_menu = None;
        self.export_prompt = Some(ExportPrompt {
            session,
            kind,
            input: PromptInput {
                text: filename.chars().collect(),
                cursor: filename.chars().count(),
            },
            error: None,
            saved: None,
        });
        self.feedback = None;
        true
    }

    /// Open the two-action export picker for the Session view in `pane`.
    pub(crate) fn open_export_menu(&mut self, pane: crate::bsp::PaneId) -> bool {
        if self.export_menu.is_some_and(|menu| menu.pane == pane) {
            self.export_menu = None;
            return true;
        }
        let session = self
            .session_view(pane)
            .and_then(|view| self.win.views.get(view).session);
        let Some(session) = session else {
            self.feedback = Some("Export unavailable · no session selected".into());
            return false;
        };
        if self.ws.session_access(session).is_none() {
            self.feedback = Some("Export unavailable · no recorded session".into());
            return false;
        }
        self.export_prompt = None;
        self.export_menu = Some(ExportMenu { pane, selected: 0 });
        self.feedback = None;
        true
    }

    pub(crate) fn handle_export_menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(menu) = self.export_menu else {
            return false;
        };
        const KINDS: [SessionExportKind; 2] =
            [SessionExportKind::Transcript, SessionExportKind::Evidence];
        match key.code {
            KeyCode::Esc => self.export_menu = None,
            KeyCode::Up => {
                if let Some(menu) = self.export_menu.as_mut() {
                    menu.selected = menu.selected.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Tab => {
                if let Some(menu) = self.export_menu.as_mut() {
                    menu.selected = (menu.selected + 1).min(KINDS.len() - 1);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let kind = KINDS[menu.selected.min(KINDS.len() - 1)];
                self.open_export_prompt_kind(menu.pane, kind);
            }
            KeyCode::Char('t' | 'T') => {
                self.open_export_prompt_kind(menu.pane, SessionExportKind::Transcript);
            }
            KeyCode::Char('e' | 'E') => {
                self.open_export_prompt_kind(menu.pane, SessionExportKind::Evidence);
            }
            _ => {}
        }
        true
    }

    fn transcript_markdown(&self, session: SessionId) -> Result<String, String> {
        let record = self
            .ws
            .get(session)
            .ok_or_else(|| "Session has no recorded content to export.".to_owned())?;
        if let Some(snapshot) = record.installed_snapshot() {
            return Ok(crate::session::transcript_with_settings(
                snapshot,
                &self.detail_settings,
            ));
        }
        // During playback of a recorded session the open prefix replaces the
        // installed snapshot. Transcript export must still cover the complete
        // recording, so re-read that immutable source into one snapshot.
        if record.playback().is_some() {
            if let Some(path) = record.recording_path() {
                let adapter = record.harness();
                let snapshot = crate::session::import(&adapter, path)
                    .map_err(|error| format!("Cannot read recording: {error}"))?;
                return Ok(crate::session::transcript_with_settings(
                    &snapshot,
                    &self.detail_settings,
                ));
            }
        }
        Err("Session has no recorded content to export.".into())
    }

    /// The actual create-new write path shared by the prompt and tests.
    #[allow(dead_code)]
    pub(crate) fn write_session_export(
        &self,
        session: SessionId,
        destination: &str,
    ) -> Result<PathBuf, String> {
        self.write_session_export_kind(session, destination, SessionExportKind::Evidence)
    }

    /// Write one session transcript with current persisted Detail settings.
    #[allow(dead_code)]
    pub(crate) fn write_session_transcript_export(
        &self,
        session: SessionId,
        destination: &str,
    ) -> Result<PathBuf, String> {
        self.write_session_export_kind(session, destination, SessionExportKind::Transcript)
    }

    pub(crate) fn write_session_export_kind(
        &self,
        session: SessionId,
        destination: &str,
        kind: SessionExportKind,
    ) -> Result<PathBuf, String> {
        let markdown = match kind {
            SessionExportKind::Transcript => self.transcript_markdown(session)?,
            SessionExportKind::Evidence => self
                .ws
                .session_access(session)
                .ok_or_else(|| "Session has no recorded content to export.".to_owned())?
                .markdown_execution(),
        };
        crate::export::write_new_markdown(destination, &markdown)
    }

    pub(crate) fn submit_export_prompt(&mut self, mut prompt: ExportPrompt) {
        if prompt.saved.is_some() {
            self.export_prompt = Some(prompt);
            return;
        }
        let destination: String = prompt.input.text.iter().collect();
        match self.write_session_export_kind(prompt.session, &destination, prompt.kind) {
            Ok(path) => {
                let saved = path.display().to_string();
                prompt.error = None;
                prompt.saved = Some(saved.clone());
                self.feedback = Some(format!("Exported to {saved}"));
            }
            Err(reason) => {
                prompt.error = Some(reason.clone());
                self.feedback = Some(format!("Export failed · {reason}"));
            }
        }
        self.export_prompt = Some(prompt);
    }
}
