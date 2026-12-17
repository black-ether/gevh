//! Complete chronological Execution Markdown export by workspace session identity.
//!
//! Serialization happens only when an export is requested. The session is
//! resolved through the workspace and written with create-new semantics so an
//! existing file is never overwritten silently.

use super::*;
use crate::session::SessionTitle;
use std::io::{self, Write};
use std::path::PathBuf;

/// Sanitize one filename stem for the supported desktop platforms. The result
/// contains no path separators or Windows-forbidden characters, never ends in
/// a dot or space, and avoids reserved Windows device names.
pub(crate) fn sanitize_export_filename(stem: &str) -> String {
    const MAX_CHARS: usize = 100;
    let mut out = String::new();
    for ch in stem.trim().chars() {
        if out.chars().count() >= MAX_CHARS {
            break;
        }
        let mapped = if ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            '_'
        } else {
            ch
        };
        out.push(mapped);
    }
    let mut cleaned = out.trim().trim_matches(['.', ' ', '\t']).to_owned();
    if cleaned.is_empty() {
        cleaned = "session".into();
    }
    let base = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        cleaned.insert(0, '_');
    }
    cleaned
}

impl App {
    /// Default export filename derived from the session title when established,
    /// else its native identity, else its workspace identity.
    pub(crate) fn default_export_filename(&self, session: SessionId) -> Option<String> {
        let summary = self.ws.session_summary(session)?;
        let identity = match &summary.title {
            SessionTitle::Established(title) if !title.trim().is_empty() => title.trim().to_owned(),
            _ => summary
                .native_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("session-{}", summary.id)),
        };
        let harness = summary.harness.trim();
        let harness = if harness.is_empty() {
            "session"
        } else {
            harness
        };
        Some(format!(
            "{}.md",
            sanitize_export_filename(&format!("{harness}-{identity}"))
        ))
    }

    /// Open the export path prompt for the Session view displayed in `pane`.
    pub(crate) fn open_export_prompt(&mut self, pane: crate::bsp::PaneId) -> bool {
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
            .default_export_filename(session)
            .unwrap_or_else(|| "session.md".into());
        self.export_prompt = Some(ExportPrompt {
            session,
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

    /// The actual `create_new` write path, shared by the prompt and tests.
    pub(crate) fn write_session_export(
        &self,
        session: SessionId,
        destination: &str,
    ) -> Result<PathBuf, String> {
        let destination = destination.trim();
        let destination = destination
            .strip_prefix('"')
            .and_then(|path| path.strip_suffix('"'))
            .unwrap_or(destination);
        if destination.is_empty() {
            return Err("Enter an export path.".into());
        }
        let markdown = self
            .ws
            .session_access(session)
            .ok_or_else(|| "Session has no recorded content to export.".to_owned())?
            .markdown_execution();
        let path = std::path::absolute(destination)
            .map_err(|error| format!("Invalid export path: {error}"))?;
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(format!("{} already exists.", path.display()));
            }
            Err(error) => {
                return Err(format!("Cannot create {}: {error}", path.display()));
            }
        };
        if let Err(error) = file.write_all(markdown.as_bytes()) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(format!("Cannot write {}: {error}", path.display()));
        }
        Ok(path)
    }

    pub(crate) fn submit_export_prompt(&mut self, mut prompt: ExportPrompt) {
        if prompt.saved.is_some() {
            self.export_prompt = Some(prompt);
            return;
        }
        let destination: String = prompt.input.text.iter().collect();
        match self.write_session_export(prompt.session, &destination) {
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
