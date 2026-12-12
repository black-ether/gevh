mod codex;
mod gev;
mod model;
#[cfg(test)]
mod tests;
use model::*;
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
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
fn import(adapter: &str, path: &Path) -> std::io::Result<Session> {
    let mut s = Session {
        source: format!("{}:{}", adapter, path.canonicalize()?.display()),
        ..Default::default()
    };
    // A snapshot belongs to exactly one built-in reader.
    let mut codex = match adapter {
        "codex" => Some(codex::State::default()),
        "gev" => None,
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "unknown adapter",
            ))
        }
    };
    for (index, line) in BufReader::new(File::open(path)?).split(b'\n').enumerate() {
        let n = index + 1;
        let bytes = line?;
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(row) if row.is_object() => match &mut codex {
                None => gev::read(&mut s, path, n, &row),
                Some(state) => state.read(&mut s, n, &row),
            },
            _ => s.diagnostics.push((n, "malformed record".into())),
        }
    }
    if let Some(mut state) = codex {
        state.finish(&mut s)
    } else {
        gev::finish(&mut s)
    }
    Ok(s)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !(2..=3).contains(&args.len()) || !matches!(args[0].as_str(), "gev" | "codex") {
        return Err("usage: inspect gev|codex FILE [ROUND_NUMBER]".into());
    }
    let s = import(&args[0], Path::new(&args[1]))?;
    let view = s
        .projection(args.get(2).map(|x| x.parse()).transpose()?)
        .ok_or("round not found")?;
    println!("{}", serde_json::to_string_pretty(&view)?);
    Ok(())
}
