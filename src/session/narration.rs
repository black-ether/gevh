//! Ordered text from a Gev response sidecar. Equal frames share one recorded
//! position. The order of segments within that position is unspecified.
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Segment {
    pub frame: Option<u64>,
    pub role: String,
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fidelity: Option<String>,
}

impl Segment {
    pub fn unavailable(&self) -> String {
        format!(
            "{} unavailable ({})",
            self.label(),
            self.fidelity.as_deref().unwrap_or("missing")
        )
    }

    pub fn label(&self) -> &str {
        match self.role.as_str() {
            "thinking" => "Thinking",
            "commentary" => "Commentary",
            "assistant" => "Assistant",
            _ => "Narration",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Capture {
    pub line: usize,
    pub segments: Vec<Segment>,
    pub partial: bool,
    pub malformed: bool,
}

impl Capture {
    pub fn read(body: &Value, line: usize) -> Option<Self> {
        let narration = &body["narration"];
        if narration["version"].as_u64() != Some(1) {
            return None;
        }
        let mut capture = Self {
            line,
            segments: Vec::new(),
            partial: body["partial"] == true || narration["partial"] == true,
            malformed: false,
        };
        let Some(segments) = narration["segments"].as_array() else {
            capture.malformed = true;
            return Some(capture);
        };
        for segment in segments {
            let frame = segment["frame"].as_u64();
            let role = segment["role"].as_str().unwrap_or("unknown");
            if frame.is_none()
                || !matches!(role, "thinking" | "commentary" | "assistant" | "tool_batch")
            {
                capture.malformed = true;
            }
            let mut fidelity = segment["fidelity"].as_str().map(str::to_owned);
            let text = if role == "tool_batch" || fidelity.is_some() {
                None
            } else {
                let text = segment_text(body, segment);
                if text.is_none() {
                    capture.malformed = true;
                    fidelity = Some("invalid_source_range".into());
                }
                text.map(str::to_owned)
            };
            capture.segments.push(Segment {
                frame,
                role: role.into(),
                text,
                fidelity,
            });
        }
        capture
            .segments
            .sort_by_key(|segment| segment.frame.unwrap_or(u64::MAX));
        Some(capture)
    }
}

fn segment_text<'a>(body: &'a Value, segment: &Value) -> Option<&'a str> {
    let source = segment["source"].as_str()?;
    if !matches!(source, "reasoning" | "reasoning_detail_text" | "content") {
        return None;
    }
    let [start, end] = segment["bytes"].as_array()?.as_slice() else {
        return None;
    };
    let start = usize::try_from(start.as_u64()?).ok()?;
    let end = usize::try_from(end.as_u64()?).ok()?;
    body[source].as_str()?.get(start..end)
}
