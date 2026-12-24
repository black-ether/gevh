use super::*;

// Accept only a plain filename inside this capture's payloads directory.
fn payload(path: &Path, name: &str) -> Option<Vec<u8>> {
    let file = name.strip_prefix("payloads/")?;
    if file.starts_with('.')
        || !file
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return None;
    }
    let root = path.parent()?.canonicalize().ok()?;
    let target = root.join(name).canonicalize().ok()?;
    if target.parent()? != root.join("payloads") || !target.is_file() {
        return None;
    }
    std::fs::read(target).ok()
}

fn reference(p: &Value) -> Option<&str> {
    let field = match p["kind"].as_str()? {
        "request_end" => "response",
        "request_start" | "retrieval" => "payload",
        _ => return None,
    };
    p[field].as_str()
}

pub(super) fn sidecar(path: &Path, p: &Value) -> Option<Vec<u8>> {
    payload(path, reference(p)?)
}

// A live writer may still be publishing this payload. Validate the exact
// bytes that will be reduced, without reopening the sidecar.
pub(super) fn pending(row: &Value, bytes: Option<&[u8]>) -> bool {
    reference(row).is_some()
        && bytes.is_none_or(|bytes| {
            row["sha256"]
                .as_str()
                .is_some_and(|hash| digest(bytes) != hash)
                || (row["kind"] != "retrieval" && serde_json::from_slice::<Value>(bytes).is_err())
        })
}

fn title_metadata(value: &Value) -> Option<SessionTitle> {
    match value {
        Value::String(title) if !title.is_empty() => Some(SessionTitle::Established(title.clone())),
        Value::String(_) | Value::Null => Some(SessionTitle::Cleared),
        _ => None,
    }
}

fn non_empty(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn porcelain_char(value: Option<&Value>) -> Option<char> {
    let text = value?.as_str()?;
    let mut chars = text.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

fn file_status(value: Option<&Value>) -> RepositoryFileStatus {
    let Some(object) = value.and_then(Value::as_object) else {
        return RepositoryFileStatus::default();
    };
    let state = object
        .get("state")
        .and_then(Value::as_str)
        .and_then(RepositoryFileState::from_recording)
        .unwrap_or_default();
    let flag = |key| object.get(key).and_then(Value::as_bool).unwrap_or(false);
    RepositoryFileStatus {
        state,
        staged: flag("staged"),
        unstaged: flag("unstaged"),
        index: porcelain_char(object.get("index")),
        worktree: porcelain_char(object.get("worktree")),
    }
}

/// Decode one recorded repository value. `null` is explicit unavailability or
/// leaving a repository; an object must carry the required root and name.
fn repository_metadata(value: &Value) -> Option<SessionRepository> {
    match value {
        Value::Null => Some(SessionRepository::Cleared),
        Value::Object(object) => {
            let root = non_empty(object.get("root"))?;
            let name = non_empty(object.get("name"))?;
            Some(SessionRepository::Present(Repository {
                working_dir: non_empty(object.get("working_dir")),
                root: Some(root),
                name: Some(name),
                branch: non_empty(object.get("branch")),
                detached: object
                    .get("detached")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                head: non_empty(object.get("head")),
                file_status: file_status(object.get("file_status")),
            }))
        }
        _ => None,
    }
}

pub(super) fn read(s: &mut Session, bytes: Option<Vec<u8>>, n: usize, p: &Value) {
    let event = p["kind"].as_str().unwrap_or_default();
    if let Some(session) = id(&p["session_id"]) {
        if s.session_id.get_or_insert(session.clone()) != &session {
            s.diagnostics.push((n, "foreign session".into()));
            return;
        }
    }
    let turn = id(&p["turn_id"]);
    let mut obs = observe(n, p, p, event);
    let request = key(&p["request_id"], n);
    match event {
        "session_start" => {
            if let Some(title) = p.get("title").and_then(title_metadata) {
                s.metadata.title = title;
            }
            if let Some(repository) = p.get("repository").and_then(repository_metadata) {
                s.metadata.repository = repository;
            }
            s.records.push(obs);
        }
        "metadata_update" => {
            // Metadata is not activity: it changes only the shared title and
            // never contributes an observation, brick, context entry or round.
            if let Some(title) = p.get("title").and_then(title_metadata) {
                s.metadata.title = title;
            }
        }
        "repository_update" => {
            // Repository metadata is not activity either: it only updates the
            // shared metadata and never contributes an observation, brick,
            // context entry or model round.
            if let Some(repository) = p.get("repository").and_then(repository_metadata) {
                s.metadata.repository = repository;
            }
        }
        "session_end" => s.records.push(obs),
        "turn_start" | "turn_end" => {
            if let Some(t) = turn {
                s.turns.entry(t).or_default().push(obs)
            } else {
                s.diagnostics.push((n, "missing turn".into()))
            }
        }
        "request_start" | "request_end" | "retrieval" => {
            let end = event == "request_end";
            let field = if end { "response" } else { "payload" };
            obs.native.insert(field.into(), p[field].clone());
            let bytes = bytes.filter(|b| p["sha256"].as_str().is_none_or(|hash| digest(b) == hash));
            if event == "retrieval" {
                obs.native.insert("need".into(), p["need"].clone());
                let item = s.item(
                    n,
                    "result",
                    bytes.and_then(|b| String::from_utf8(b).ok()).into(),
                );
                let parent = s.activity_id(&Kind::Model, &turn, &request);
                let a = s.activity(Kind::Retrieval, turn, key(&p["retrieval_id"], n), obs);
                if p["request_id"].is_null() {
                    a.gaps.push("missing request link".into())
                } else {
                    a.links.push(Link::RequestedBy(parent))
                }
                a.details.push(item);
                return;
            }
            let body = bytes
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .unwrap_or_default();
            let items = if end {
                obs.native.insert("partial".into(), body["partial"].clone());
                vec![s.item(n, "assistant", body["content"].clone())]
            } else if let Some(messages) = body["messages"].as_array() {
                messages
                    .iter()
                    .map(|m| {
                        s.item(
                            n,
                            m["role"].as_str().unwrap_or("unknown"),
                            m["content"].clone(),
                        )
                    })
                    .collect()
            } else {
                vec![s.item(n, "unknown", Value::Null)]
            };
            let r = s
                .activity(Kind::Model, turn, request, obs)
                .round
                .as_mut()
                .unwrap();
            if items.iter().any(|i| i.content_id.is_none()) {
                r.gaps
                    .push(format!("missing, malformed or mismatched {field}"))
            }
            if p["redacted"] == true {
                r.gaps.push("redacted payload".into())
            }
            if end {
                r.outputs = items;
                if p["usage"].is_object() {
                    r.usage = Some(p["usage"].clone())
                }
            } else {
                r.inputs = items
            }
        }
        _ => s.diagnostics.push((n, format!("unknown {event}"))),
    }
}
pub fn finish(s: &mut Session) {
    let models: Vec<_> = s
        .execution()
        .filter(|a| a.round.is_some())
        .map(|a| a.id.clone())
        .collect();
    let mut updates: Vec<(usize, bool, Vec<&'static str>)> = Vec::new();
    for (idx, a) in s.activities.iter().enumerate() {
        let unresolved = a
            .links
            .iter()
            .any(|l| matches!(l,Link::RequestedBy(id) if !models.contains(id)));
        let mut round_gaps: Vec<&'static str> = Vec::new();
        if a.round.is_some() {
            for event in ["request_start", "request_end"] {
                if !a.records.iter().any(|o| o.event == event) {
                    round_gaps.push(if event == "request_start" {
                        "missing request_start"
                    } else {
                        "missing request_end"
                    });
                }
            }
        }
        if unresolved || !round_gaps.is_empty() {
            updates.push((idx, unresolved, round_gaps));
        }
    }
    for (idx, unresolved, round_gaps) in updates {
        let a = s.activity_mut(idx);
        if unresolved {
            a.gaps.push("unresolved request".into());
        }
        if let Some(r) = &mut a.round {
            for gap in round_gaps {
                r.gaps.push(gap.into());
            }
        }
    }
}

pub(crate) fn recordings(
    root: &Path,
    seen: &std::collections::HashSet<PathBuf>,
) -> io::Result<Vec<PathBuf>> {
    if !root.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("invalid pane root"));
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let file = entry.path().join("events.jsonl");
        if seen.contains(&file) {
            continue;
        }
        match file.symlink_metadata() {
            Ok(m) if m.is_file() && m.len() == 0 => continue,
            Ok(m)
                if m.is_file()
                    && file.canonicalize()?.parent().and_then(Path::parent)
                        == Some(root.canonicalize()?.as_path()) =>
            {
                found.push(file);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            _ => return Err(io::Error::other("invalid gev recording")),
        }
    }
    Ok(found)
}

pub(crate) fn ended(session: &Session) -> bool {
    session.records.last().is_some_and(|o| {
        o.event == "session_end"
            && session
                .raw_records
                .last_key_value()
                .is_some_and(|(&line, _)| line == o.line)
    })
}
