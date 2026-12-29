//! Local terminal recording transcript rendering.
//!
//! The IPC operation only supplies recording identity, path and state. The CLI
//! reads the JSONL recording locally because transcripts can be much larger
//! than bounded IPC response frames. Rendering is bounded by rendered lines and
//! never forwards base64 through the transcript output.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde::Deserialize;

const FORMAT_NAME: &str = "gevh-terminal-recording";
const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TranscriptRecord {
    pub seq: u64,
    pub timestamp_unix_ms: u64,
    pub kind: String,
    pub origin: Option<String>,
    pub text: Option<String>,
    pub columns: Option<u16>,
    pub rows: Option<u16>,
    pub dropped_events: Option<u64>,
    pub dropped_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenderedTranscript {
    pub end_complete: Option<bool>,
    pub records: Vec<TranscriptRecord>,
    pub text: String,
    pub truncated: bool,
    pub total_lines: usize,
    pub shown_lines: usize,
}

impl RenderedTranscript {
    pub(crate) fn plain_output(&self) -> String {
        let mut output = String::new();
        if self.truncated {
            use std::fmt::Write as _;
            let _ = writeln!(
                output,
                "[transcript truncated: showing last {} of {} lines]",
                self.shown_lines, self.total_lines
            );
        }
        output.push_str(&self.text);
        output
    }
}

#[derive(Debug)]
pub(crate) enum TranscriptError {
    Io(io::Error),
    Format(String),
}

impl std::fmt::Display for TranscriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Format(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for TranscriptError {}

impl From<io::Error> for TranscriptError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Deserialize)]
struct RawRecord {
    format: Option<String>,
    version: Option<u32>,
    seq: Option<u64>,
    timestamp_unix_ms: Option<u64>,
    kind: String,
    origin: Option<String>,
    bytes: Option<String>,
    encoding: Option<String>,
    columns: Option<u16>,
    rows: Option<u16>,
    dropped_events: Option<u64>,
    dropped_bytes: Option<u64>,
    complete: Option<bool>,
}

struct LinePiece {
    plain: String,
    json_text: Option<String>,
}

struct EventEntry {
    seq: u64,
    timestamp_unix_ms: u64,
    kind: String,
    origin: Option<String>,
    columns: Option<u16>,
    rows: Option<u16>,
    dropped_events: Option<u64>,
    dropped_bytes: Option<u64>,
    pieces: VecDeque<LinePiece>,
}

/// Read a v1 terminal recording and render its event records, keeping only the
/// last `tail` rendered lines (`0` keeps all). A trailing line without a newline
/// is treated as a partial live-writer flush and skipped without error.
pub(crate) fn read_recording(
    path: &Path,
    tail: usize,
) -> Result<RenderedTranscript, TranscriptError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut events: VecDeque<EventEntry> = VecDeque::new();
    let mut total_lines = 0usize;
    let mut retained_lines = 0usize;
    let mut end_complete = None;
    let mut line = Vec::new();
    let mut line_number = 0u64;

    loop {
        line.clear();
        let count = reader.read_until(b'\n', &mut line)?;
        if count == 0 {
            break;
        }
        line_number += 1;
        if !line.ends_with(b"\n") {
            // Live recordings flush about once per second; the writer may be in
            // the middle of this final line. Never error or render it.
            break;
        }
        line.pop();
        if line.ends_with(b"\r") {
            line.pop();
        }
        if line.is_empty() {
            continue;
        }
        let raw: RawRecord = serde_json::from_slice(&line).map_err(|error| {
            TranscriptError::Format(format!(
                "invalid recording JSON at line {line_number}: {error}"
            ))
        })?;
        if let Some(format) = raw.format.as_deref() {
            if format != FORMAT_NAME {
                return Err(TranscriptError::Format(format!(
                    "unsupported recording format {format:?} at line {line_number}"
                )));
            }
        }
        if let Some(version) = raw.version {
            if version != FORMAT_VERSION {
                return Err(TranscriptError::Format(format!(
                    "unsupported recording version {version} at line {line_number}"
                )));
            }
        }
        if let Some(encoding) = raw.encoding.as_deref() {
            if encoding != "base64" {
                return Err(TranscriptError::Format(format!(
                    "unsupported recording byte encoding {encoding:?} at line {line_number}"
                )));
            }
        }

        let entry = match raw.kind.as_str() {
            "output" => {
                let bytes = decode_record_bytes(&raw, line_number)?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let pieces = split_output_pieces(&text);
                Some(EventEntry {
                    seq: require_seq(&raw, line_number)?,
                    timestamp_unix_ms: require_timestamp(&raw, line_number)?,
                    kind: "output".into(),
                    origin: None,
                    columns: None,
                    rows: None,
                    dropped_events: None,
                    dropped_bytes: None,
                    pieces,
                })
            }
            "input" => {
                let origin = raw.origin.clone().ok_or_else(|| {
                    TranscriptError::Format(format!(
                        "input record at line {line_number} is missing origin"
                    ))
                })?;
                let bytes = decode_record_bytes(&raw, line_number)?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let pieces = split_input_pieces(&origin, &text);
                Some(EventEntry {
                    seq: require_seq(&raw, line_number)?,
                    timestamp_unix_ms: require_timestamp(&raw, line_number)?,
                    kind: "input".into(),
                    origin: Some(origin),
                    columns: None,
                    rows: None,
                    dropped_events: None,
                    dropped_bytes: None,
                    pieces,
                })
            }
            "resize" => {
                let columns = raw.columns.ok_or_else(|| {
                    TranscriptError::Format(format!(
                        "resize record at line {line_number} is missing columns"
                    ))
                })?;
                let rows = raw.rows.ok_or_else(|| {
                    TranscriptError::Format(format!(
                        "resize record at line {line_number} is missing rows"
                    ))
                })?;
                let plain = format!("[resize {columns}x{rows}]\n");
                Some(EventEntry {
                    seq: require_seq(&raw, line_number)?,
                    timestamp_unix_ms: require_timestamp(&raw, line_number)?,
                    kind: "resize".into(),
                    origin: None,
                    columns: Some(columns),
                    rows: Some(rows),
                    dropped_events: None,
                    dropped_bytes: None,
                    pieces: VecDeque::from([LinePiece {
                        plain,
                        json_text: None,
                    }]),
                })
            }
            "recording_gap" => {
                let dropped_events = raw.dropped_events.ok_or_else(|| {
                    TranscriptError::Format(format!(
                        "recording_gap at line {line_number} is missing dropped_events"
                    ))
                })?;
                let dropped_bytes = raw.dropped_bytes.ok_or_else(|| {
                    TranscriptError::Format(format!(
                        "recording_gap at line {line_number} is missing dropped_bytes"
                    ))
                })?;
                let plain =
                    format!("[recording gap: {dropped_events} events, {dropped_bytes} bytes]\n");
                Some(EventEntry {
                    seq: require_seq(&raw, line_number)?,
                    timestamp_unix_ms: require_timestamp(&raw, line_number)?,
                    kind: "recording_gap".into(),
                    origin: None,
                    columns: None,
                    rows: None,
                    dropped_events: Some(dropped_events),
                    dropped_bytes: Some(dropped_bytes),
                    pieces: VecDeque::from([LinePiece {
                        plain,
                        json_text: None,
                    }]),
                })
            }
            "recording_end" => {
                end_complete = raw.complete;
                None
            }
            _ => None,
        };
        if let Some(entry) = entry {
            let entry_lines = entry.pieces.len();
            total_lines = total_lines.saturating_add(entry_lines);
            retained_lines = retained_lines.saturating_add(entry_lines);
            events.push_back(entry);
            if tail > 0 {
                trim_tail(&mut events, &mut retained_lines, tail);
            }
        }
    }

    let mut records = Vec::with_capacity(events.len());
    let mut text = String::new();
    for event in events {
        for piece in &event.pieces {
            text.push_str(&piece.plain);
        }
        let json_text = match event.kind.as_str() {
            "output" | "input" => Some(
                event
                    .pieces
                    .iter()
                    .filter_map(|piece| piece.json_text.as_deref())
                    .collect::<String>(),
            ),
            _ => None,
        };
        records.push(TranscriptRecord {
            seq: event.seq,
            timestamp_unix_ms: event.timestamp_unix_ms,
            kind: event.kind,
            origin: event.origin,
            text: json_text,
            columns: event.columns,
            rows: event.rows,
            dropped_events: event.dropped_events,
            dropped_bytes: event.dropped_bytes,
        });
    }
    let shown_lines = retained_lines;
    let truncated = total_lines > shown_lines;
    Ok(RenderedTranscript {
        end_complete,
        records,
        text,
        truncated,
        total_lines,
        shown_lines,
    })
}

fn require_seq(raw: &RawRecord, line_number: u64) -> Result<u64, TranscriptError> {
    raw.seq.ok_or_else(|| {
        TranscriptError::Format(format!(
            "{} record at line {line_number} is missing seq",
            raw.kind
        ))
    })
}

fn require_timestamp(raw: &RawRecord, line_number: u64) -> Result<u64, TranscriptError> {
    raw.timestamp_unix_ms.ok_or_else(|| {
        TranscriptError::Format(format!(
            "{} record at line {line_number} is missing timestamp_unix_ms",
            raw.kind
        ))
    })
}

fn decode_record_bytes(raw: &RawRecord, line_number: u64) -> Result<Vec<u8>, TranscriptError> {
    let encoded = raw.bytes.as_deref().ok_or_else(|| {
        TranscriptError::Format(format!(
            "{} record at line {line_number} is missing bytes",
            raw.kind
        ))
    })?;
    decode_base64(encoded).map_err(|reason| {
        TranscriptError::Format(format!(
            "invalid base64 in {} record at line {line_number}: {reason}",
            raw.kind
        ))
    })
}

fn split_output_pieces(text: &str) -> VecDeque<LinePiece> {
    split_line_chunks(text)
        .into_iter()
        .map(|piece| LinePiece {
            plain: piece.clone(),
            json_text: Some(piece),
        })
        .collect()
}

fn split_input_pieces(origin: &str, text: &str) -> VecDeque<LinePiece> {
    let chunks = split_line_chunks(text);
    let mut pieces = VecDeque::new();
    for (index, chunk) in chunks.into_iter().enumerate() {
        let mut plain = if index == 0 {
            format!("[input:{origin}] {chunk}")
        } else {
            chunk.clone()
        };
        if !plain.ends_with('\n') && index + 1 == text_chunk_count(text) {
            plain.push('\n');
        }
        pieces.push_back(LinePiece {
            plain,
            json_text: Some(chunk),
        });
    }
    pieces
}

fn text_chunk_count(text: &str) -> usize {
    split_line_chunks(text).len()
}

fn split_line_chunks(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut pieces = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(index) = rest.find('\n') {
            let (line, tail) = rest.split_at(index + 1);
            pieces.push(line.to_owned());
            rest = tail;
        } else {
            pieces.push(rest.to_owned());
            rest = "";
        }
    }
    pieces
}

fn trim_tail(events: &mut VecDeque<EventEntry>, retained_lines: &mut usize, tail: usize) {
    while *retained_lines > tail {
        let excess = *retained_lines - tail;
        let Some(front) = events.front_mut() else {
            *retained_lines = 0;
            break;
        };
        if front.pieces.len() <= excess {
            *retained_lines -= front.pieces.len();
            events.pop_front();
        } else {
            front.pieces.drain(..excess);
            *retained_lines -= excess;
        }
    }
}

fn decode_base64(text: &str) -> Result<Vec<u8>, &'static str> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("length is not a multiple of four");
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.len() / 4;
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index + 1 == chunks;
        let value = |byte: u8| -> Result<u32, &'static str> {
            TABLE
                .iter()
                .position(|&candidate| candidate == byte)
                .map(|position| position as u32)
                .ok_or("invalid base64 character")
        };
        let a = value(chunk[0])?;
        let b = value(chunk[1])?;
        let c_padding = chunk[2] == b'=';
        let d_padding = chunk[3] == b'=';
        if c_padding && !d_padding {
            return Err("invalid base64 padding");
        }
        if (c_padding || d_padding) && !last {
            return Err("base64 padding before final quartet");
        }
        let c = if c_padding { 0 } else { value(chunk[2])? };
        let d = if d_padding { 0 } else { value(chunk[3])? };
        output.push(((a << 2) | (b >> 4)) as u8);
        if !c_padding {
            output.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
        }
        if !d_padding {
            output.push((((c & 0x03) << 6) | d) as u8);
        }
    }
    Ok(output)
}

pub(crate) fn timestamp_rfc3339(timestamp_unix_ms: u64) -> String {
    let timestamp = i128::from(timestamp_unix_ms)
        .checked_mul(1_000_000)
        .and_then(|nanos| time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok())
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        timestamp.year(),
        u8::from(timestamp.month()),
        timestamp.day(),
        timestamp.hour(),
        timestamp.minute(),
        timestamp.second(),
        timestamp.millisecond()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_recording(
        lines: &[&str],
        partial: Option<&str>,
    ) -> (crate::temp::TestDir, std::path::PathBuf) {
        let dir = crate::temp::TestDir::new("transcript-reader");
        let path = dir.path().join("recording.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            file.write_all(line.as_bytes()).unwrap();
            file.write_all(b"\n").unwrap();
        }
        if let Some(partial) = partial {
            file.write_all(partial.as_bytes()).unwrap();
        }
        file.flush().unwrap();
        (dir, path)
    }

    const START: &str = r#"{"format":"gevh-terminal-recording","version":1,"seq":1,"timestamp_unix_ms":1000,"kind":"terminal_start","recording_id":"abc","encoding":"base64","shell":{"path":"/bin/sh","title":"sh","argv":["/bin/sh"]},"initial_columns":80,"initial_rows":24,"working_directory":null,"capture_input":true,"capture_output":true}"#;

    #[test]
    fn renders_origins_resize_gap_and_skips_partial_final_line() {
        let lines = [
            START,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":2,"timestamp_unix_ms":1001,"kind":"input","origin":"paste","bytes":"ZWNobyBoaQo="}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":3,"timestamp_unix_ms":1002,"kind":"output","bytes":"aGVsbG8K"}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":4,"timestamp_unix_ms":1003,"kind":"resize","columns":160,"rows":48}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":5,"timestamp_unix_ms":1004,"kind":"recording_gap","reason":"queue_saturation","dropped_events":2,"dropped_bytes":99,"first_timestamp_unix_ms":1004,"last_timestamp_unix_ms":1004}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":6,"timestamp_unix_ms":1005,"kind":"input","origin":"key","bytes":"eA=="}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":7,"timestamp_unix_ms":1006,"kind":"recording_end","complete":true,"event_count":6,"terminal_end_confirmed":true}"#,
        ];
        let (_dir, path) =
            write_recording(&lines, Some("{\"seq\":8,\"kind\":\"output\",\"bytes\":\""));
        let rendered = read_recording(&path, 0).unwrap();
        assert_eq!(rendered.end_complete, Some(true));
        assert!(!rendered.truncated);
        assert_eq!(rendered.total_lines, 5);
        assert_eq!(rendered.shown_lines, 5);
        assert!(!rendered.plain_output().starts_with("[transcript truncated"));
        assert_eq!(
            rendered.text,
            "[input:paste] echo hi\nhello\n[resize 160x48]\n[recording gap: 2 events, 99 bytes]\n[input:key] x\n"
        );
        assert_eq!(rendered.records.len(), 5);
        assert_eq!(rendered.records[0].kind, "input");
        assert_eq!(rendered.records[0].origin.as_deref(), Some("paste"));
        assert_eq!(rendered.records[0].text.as_deref(), Some("echo hi\n"));
        assert_eq!(rendered.records[3].kind, "recording_gap");
        assert_eq!(rendered.records[3].dropped_events, Some(2));
        assert_eq!(rendered.records[3].dropped_bytes, Some(99));
    }

    #[test]
    fn tail_bounds_last_rendered_lines() {
        let lines = [
            START,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":2,"timestamp_unix_ms":1001,"kind":"output","bytes":"b25lCg=="}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":3,"timestamp_unix_ms":1002,"kind":"output","bytes":"dHdvCg=="}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":4,"timestamp_unix_ms":1003,"kind":"resize","columns":100,"rows":30}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":5,"timestamp_unix_ms":1004,"kind":"output","bytes":"dGhyZWUK"}"#,
        ];
        let (_dir, path) = write_recording(&lines, None);
        let rendered = read_recording(&path, 2).unwrap();
        assert_eq!(rendered.text, "[resize 100x30]\nthree\n");
        assert!(rendered.truncated);
        assert_eq!(rendered.total_lines, 4);
        assert_eq!(rendered.shown_lines, 2);
        assert_eq!(
            rendered.plain_output(),
            "[transcript truncated: showing last 2 of 4 lines]\n[resize 100x30]\nthree\n"
        );
        assert_eq!(rendered.records.len(), 2);
        assert_eq!(rendered.records[0].kind, "resize");
        assert_eq!(rendered.records[1].text.as_deref(), Some("three\n"));

        let huge = [
            START,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":2,"timestamp_unix_ms":1001,"kind":"output","bytes":"YQpiCmMKZAo="}"#,
        ];
        let (_dir2, path2) = write_recording(&huge, None);
        let bounded = read_recording(&path2, 2).unwrap();
        assert_eq!(bounded.text, "c\nd\n");
        assert_eq!(bounded.records[0].text.as_deref(), Some("c\nd\n"));
        assert!(bounded.truncated);
        assert_eq!(bounded.total_lines, 4);
        assert_eq!(bounded.shown_lines, 2);
    }

    #[test]
    fn truncation_metadata_and_plain_marker_cover_mid_record_and_tail_zero() {
        let lines = [
            START,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":2,"timestamp_unix_ms":1001,"kind":"output","bytes":"YWxwaGEKYmV0YQpnYW1tYQo="}"#,
            r#"{"format":"gevh-terminal-recording","version":1,"seq":3,"timestamp_unix_ms":1002,"kind":"resize","columns":90,"rows":20}"#,
        ];
        let (_dir, path) = write_recording(&lines, None);
        let full = "alpha\nbeta\ngamma\n[resize 90x20]\n";

        for tail in [0, 4, 10] {
            let rendered = read_recording(&path, tail).unwrap();
            assert!(!rendered.truncated, "tail {tail}");
            assert_eq!(rendered.total_lines, 4, "tail {tail}");
            assert_eq!(rendered.shown_lines, 4, "tail {tail}");
            assert_eq!(rendered.plain_output(), full, "tail {tail}");
        }

        let truncated = read_recording(&path, 2).unwrap();
        assert!(truncated.truncated);
        assert_eq!(truncated.total_lines, 4);
        assert_eq!(truncated.shown_lines, 2);
        assert_eq!(truncated.text, "gamma\n[resize 90x20]\n");
        assert_eq!(
            truncated.plain_output(),
            "[transcript truncated: showing last 2 of 4 lines]\ngamma\n[resize 90x20]\n"
        );
        assert_eq!(truncated.records[0].text.as_deref(), Some("gamma\n"));
    }

    #[test]
    fn malformed_complete_line_and_bad_base64_error() {
        let (_dir, path) = write_recording(&[START, "{bad"], None);
        assert!(matches!(
            read_recording(&path, 0),
            Err(TranscriptError::Format(_))
        ));
        let lines = [
            START,
            r#"{"seq":2,"timestamp_unix_ms":1,"kind":"output","bytes":"!!!"}"#,
        ];
        let (_dir2, path2) = write_recording(&lines, None);
        assert!(matches!(
            read_recording(&path2, 0),
            Err(TranscriptError::Format(_))
        ));
    }
}
