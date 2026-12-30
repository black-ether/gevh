use super::{link, Export};
use crate::session::{id, Session};
use serde_json::Value;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

struct SavedArtifact {
    invocation_id: Option<String>,
    provider_call_id: Option<String>,
    path: String,
}

pub(super) struct SavedSession {
    root: PathBuf,
    pub id: Option<String>,
    pub title: Option<String>,
    pub turns: Option<u64>,
    pub last_answer: Option<String>,
    artifacts: Vec<SavedArtifact>,
}

impl SavedSession {
    pub fn empty() -> Self {
        Self {
            root: PathBuf::new(),
            id: None,
            title: None,
            turns: None,
            last_answer: None,
            artifacts: Vec::new(),
        }
    }

    pub fn read(session: &Session, recording: &Path) -> Self {
        let parent = recording.parent().unwrap_or_else(|| Path::new("."));
        let root = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
        let recorded_id = session.native_id();
        let meta = read_metadata(&root, "meta.json", recorded_id);
        let meta_id = id(&meta["session_id"]);
        let state = read_metadata(&root, "state.json", recorded_id.or(meta_id.as_deref()));
        let artifacts = state["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|message| message["role"] == "tool_results")
            .flat_map(|message| message["results"].as_array().into_iter().flatten())
            .filter_map(|result| {
                Some(SavedArtifact {
                    invocation_id: id(&result["invocation_id"]),
                    provider_call_id: id(&result["provider_call_id"]),
                    path: result["artifact"]["path"].as_str()?.to_owned(),
                })
            })
            .collect();
        Self {
            root,
            id: meta_id,
            title: nonempty(&meta["title"]),
            turns: state["turns"].as_u64(),
            last_answer: nonempty(&state["last_answer"]),
            artifacts,
        }
    }

    pub fn artifact(&self, invocation: Option<&str>, call: Option<&str>) -> Option<&str> {
        if let Some(invocation) = invocation {
            if let Some(path) = self
                .unique_artifact(|artifact| artifact.invocation_id.as_deref() == Some(invocation))
            {
                return Some(path);
            }
        }
        let call = call?;
        self.unique_artifact(|artifact| {
            artifact.provider_call_id.as_deref() == Some(call)
                && (invocation.is_none() || artifact.invocation_id.is_none())
        })
    }

    fn unique_artifact(&self, predicate: impl Fn(&SavedArtifact) -> bool) -> Option<&str> {
        let mut matches = self.artifacts.iter().filter(|artifact| predicate(artifact));
        let path = &matches.next()?.path;
        matches
            .all(|artifact| artifact.path == *path)
            .then_some(path)
    }

    pub fn artifact_bytes(&self, saved: Option<&str>, recorded: Option<&str>) -> Option<Vec<u8>> {
        if let Some(bytes) = saved.and_then(|path| {
            let (folder, file) = path.rsplit_once(['/', '\\'])?;
            (folder.rsplit(['/', '\\']).next() == Some("artifacts"))
                .then(|| self.read_in("artifacts", file))
                .flatten()
        }) {
            return Some(bytes);
        }
        let path = recorded?;
        if saved.is_none() {
            if let Some(bytes) = path
                .rsplit(['/', '\\'])
                .next()
                .and_then(|name| self.read_in("artifacts", name))
            {
                return Some(bytes);
            }
        }
        let path = self.root.join(path);
        path.is_file().then(|| fs::read(path).ok()).flatten()
    }

    fn read_in(&self, folder: &str, name: &str) -> Option<Vec<u8>> {
        if name.is_empty() || name.contains(['/', '\\', ':']) || matches!(name, "." | "..") {
            return None;
        }
        let folder = self.root.join(folder);
        let file = folder.join(name).canonicalize().ok()?;
        (file.parent()? == folder && file.is_file())
            .then(|| fs::read(file).ok())
            .flatten()
    }

    pub fn write_context(&self, export: &mut Export, transcript: &mut String) {
        let mut sections = Vec::new();
        for (folder, extension, kind, label) in [
            ("segments", "md", "context_segment", "Closed segments"),
            (
                "trimmed-results",
                "txt",
                "trimmed_result",
                "Trimmed results",
            ),
        ] {
            let mut files: Vec<_> = fs::read_dir(self.root.join(folder))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| {
                    Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext == extension)
                })
                .collect();
            files.sort_unstable();
            let mut links = Vec::new();
            for name in files {
                if let Some(bytes) = self.read_in(folder, &name) {
                    let path = format!("{folder}/{name}");
                    links.push(link(&path));
                    export.spill(path, kind, bytes, None, None);
                }
            }
            if !links.is_empty() {
                sections.push((label, links));
            }
        }
        if !sections.is_empty() {
            transcript.push_str("## Saved context\n\n");
            for (label, links) in sections {
                writeln!(transcript, "**{label}:** {}\n", links.join(" · ")).unwrap();
            }
        }
    }
}

fn read_metadata(root: &Path, filename: &str, expected_id: Option<&str>) -> Value {
    fs::read(root.join(filename))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(|value| match (expected_id, id(&value["session_id"])) {
            (Some(expected), Some(actual)) => actual == expected,
            _ => true,
        })
        .unwrap_or_default()
}

fn nonempty(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}
