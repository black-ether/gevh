//! Shared session Markdown export naming and create-new file writing.
//!
//! Both the TUI prompt and the non-interactive CLI use these helpers so an
//! existing file is never overwritten silently.

use crate::session::{Session, SessionTitle};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionExportKind {
    Transcript,
    Evidence,
}

impl SessionExportKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Transcript => "Transcript",
            Self::Evidence => "Complete evidence",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Transcript => "-transcript",
            Self::Evidence => "",
        }
    }
}

/// Sanitize one filename stem for the supported desktop platforms. The result
/// contains no path separators or Windows-forbidden characters, never ends in
/// a dot or space, and avoids reserved Windows device names.
pub fn sanitize_export_filename(stem: &str) -> String {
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

/// Default export filename derived from the session title when established,
/// else its native identity, else the supplied fallback identity.
pub fn default_export_filename(
    harness: &str,
    title: &SessionTitle,
    native_id: Option<&str>,
    fallback_identity: Option<&str>,
    kind: SessionExportKind,
) -> String {
    let identity = match title {
        SessionTitle::Established(title) if !title.trim().is_empty() => title.trim().to_owned(),
        _ => native_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                fallback_identity
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "session".into()),
    };
    let harness = harness.trim();
    let harness = if harness.is_empty() {
        "session"
    } else {
        harness
    };
    format!(
        "{}.md",
        sanitize_export_filename(&format!("{harness}-{identity}{}", kind.suffix()))
    )
}

/// Convenience default filename for an installed session snapshot.
pub fn default_session_export_filename(session: &Session, kind: SessionExportKind) -> String {
    let harness = session
        .source
        .split_once(':')
        .map_or("session", |(name, _)| name);
    let fallback = session
        .session_id
        .as_deref()
        .map(|id| format!("session-{id}"));
    default_export_filename(
        harness,
        &session.metadata.title,
        session.native_id(),
        fallback.as_deref(),
        kind,
    )
}

/// Write one Markdown export with create-new semantics. Returns the absolute
/// path on success and removes a partial file if writing fails.
pub fn write_new_markdown(destination: &str, markdown: &str) -> Result<PathBuf, String> {
    let destination = destination.trim();
    let destination = destination
        .strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'))
        .unwrap_or(destination);
    if destination.is_empty() {
        return Err("Enter an export path.".into());
    }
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

/// Readable compatibility wrapper for callers that already have a path.
pub fn write_new_markdown_path(path: &Path, markdown: &str) -> Result<PathBuf, String> {
    write_new_markdown(&path.to_string_lossy(), markdown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_distinguish_transcript_and_evidence_without_changing_evidence_name() {
        let title = SessionTitle::Established("Plan: One/Two?".into());
        assert_eq!(
            default_export_filename(
                "gev",
                &title,
                Some("id1"),
                None,
                SessionExportKind::Evidence
            ),
            "gev-Plan_ One_Two_.md"
        );
        assert_eq!(
            default_export_filename(
                "gev",
                &title,
                Some("id1"),
                None,
                SessionExportKind::Transcript
            ),
            "gev-Plan_ One_Two_-transcript.md"
        );
    }
}
