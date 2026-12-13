mod codex;
mod gev;
mod model;
pub(crate) mod playback;
pub mod semantic;
#[cfg(test)]
mod tests;
pub use model::*;
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

fn id(v: &Value) -> Option<String> {
    match v {
        Value::String(x) if !x.is_empty() => Some(x.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn key(v: &Value, line: usize) -> String {
    id(v).map_or_else(|| format!("line:{line}"), |x| format!("native:{x}"))
}
fn observe(line: usize, row: &Value, p: &Value, event: &str) -> Observation {
    Observation {
        line,
        ordinal: row["ordinal"].as_u64(),
        event: event.into(),
        observed_at: id(&row["timestamp"]).or_else(|| id(&row["ts"])),
        duration_ms: p["duration_ms"].as_u64(),
        native: [
            "status",
            "duration",
            "started_at_ms",
            "completed_at_ms",
            "outcome",
            "exit_code",
            "phase",
            "partial",
            "model",
            "name",
            "call_id",
            "request_id",
            "retrieval_id",
            "response_id",
            "turn_id",
            "cli_version",
            "gev_version",
            "window_id",
            "compaction_response_id",
            "time_to_first_token_ms",
            "reason",
            "redacted",
            "sha256",
        ]
        .into_iter()
        .filter(|k| !p[*k].is_null())
        .map(|k| (k.to_owned(), p[k].clone()))
        .collect(),
    }
}
/// A single append-only JSONL stream. Only finish treats EOF as permanent.
pub struct Ingestor {
    session: Session,
    path: PathBuf,
    codex: Option<codex::State>,
    sidecars: Option<playback::Sidecars>,
    tail: Vec<u8>,
    line: usize,
}

impl Ingestor {
    /// The existing source path scopes IDs and locates gev sidecars.
    pub fn new(adapter: &str, path: &Path) -> io::Result<Self> {
        Self::at_path(adapter, path.canonicalize()?)
    }

    fn at_path(adapter: &str, path: PathBuf) -> io::Result<Self> {
        let codex = match adapter {
            "codex" => Some(codex::State::default()),
            "gev" => None,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown adapter",
                ))
            }
        };
        Ok(Self {
            session: Session {
                source: format!("{}:{}", adapter, path.display()),
                ..Default::default()
            },
            path,
            codex,
            sidecars: None,
            tail: vec![],
            line: 0,
        })
    }

    pub fn push(&mut self, bytes: &[u8]) {
        for chunk in bytes.split_inclusive(|b| *b == b'\n') {
            if let Some(line) = chunk.strip_suffix(b"\n") {
                self.tail.extend_from_slice(line);
                self.record();
            } else {
                self.tail.extend_from_slice(chunk);
            }
        }
    }

    fn record(&mut self) {
        self.line += 1;
        let n = self.line;
        let s = &mut self.session;
        match serde_json::from_slice::<Value>(&self.tail) {
            Ok(row) if row.is_object() => {
                match &mut self.codex {
                    None => gev::read(s, &self.path, self.sidecars.as_deref(), n, &row),
                    Some(state) => state.read(s, n, &row),
                }
                if row["type"] != "world_state" {
                    s.raw_records.insert(n, row);
                }
            }
            _ => s.diagnostics.push((n, "malformed record".into())),
        }
        self.tail.clear();
    }

    pub fn snapshot(&self) -> &Session {
        &self.session
    }

    pub fn finish(mut self) -> Session {
        if !self.tail.is_empty() {
            self.record()
        }
        if let Some(mut state) = self.codex {
            state.finish(&mut self.session)
        } else {
            gev::finish(&mut self.session)
        }
        self.session
    }
}

pub fn import(adapter: &str, path: &Path) -> io::Result<Session> {
    let mut reader = Ingestor::new(adapter, path)?;
    let mut file = File::open(path)?;
    let mut buf = [0; 16384];
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Ok(reader.finish()),
            Ok(n) => reader.push(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}
