use crate::session::model::digest;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Unavailable {
    Missing,
    Redacted,
    Encrypted,
    HashMismatch,
    Malformed,
    NoContent,
}

#[derive(Serialize)]
pub(super) struct FidelityNote {
    item: &'static str,
    reason: Unavailable,
}

impl FidelityNote {
    pub fn new(item: &'static str, reason: Unavailable) -> Self {
        Self { item, reason }
    }

    pub fn write(&self, transcript: &mut String, prefix: &str) {
        let reason = match self.reason {
            Unavailable::Missing => "missing or not recorded",
            Unavailable::Redacted => "redacted",
            Unavailable::Encrypted => "encrypted",
            Unavailable::HashMismatch => "recorded hash does not match",
            Unavailable::Malformed => "malformed",
            Unavailable::NoContent => "no answer content recorded",
        };
        writeln!(
            transcript,
            "{prefix}{} unavailable ({reason}).\n",
            self.item
        )
        .unwrap();
    }
}

/// The verified subset of sidecar content needed in addition to the session
/// model. In particular, cumulative request histories stay in the reducer.
#[derive(Default)]
pub(in crate::session) struct Payloads {
    pub(super) requests: BTreeMap<usize, Value>,
    pub(super) responses: BTreeMap<usize, Value>,
    pub(super) unavailable: BTreeMap<usize, Unavailable>,
}

impl Payloads {
    pub(in crate::session) fn verify(
        &mut self,
        line: usize,
        row: &Value,
        bytes: Option<Vec<u8>>,
    ) -> Option<Vec<u8>> {
        let kind = row["kind"].as_str().unwrap_or_default();
        if !matches!(kind, "request_start" | "request_end" | "retrieval") {
            return bytes;
        }
        match verified_payload(kind, row, bytes.as_deref()) {
            Ok(Some(mut value)) => {
                let object = value.as_object_mut().expect("verified JSON object");
                if kind == "request_start" {
                    object.retain(|key, _| matches!(key.as_str(), "messages" | "tools"));
                    if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut)
                    {
                        messages.retain(|message| {
                            matches!(message["role"].as_str(), Some("system" | "developer"))
                        });
                    }
                    self.requests.insert(line, value);
                } else {
                    object.retain(|key, _| {
                        matches!(key.as_str(), "reasoning" | "native" | "partial")
                    });
                    self.responses.insert(line, value);
                }
                bytes
            }
            Ok(None) => bytes,
            Err(reason) => {
                self.unavailable.insert(line, reason);
                None
            }
        }
    }
}

fn verified_payload(
    kind: &str,
    row: &Value,
    bytes: Option<&[u8]>,
) -> Result<Option<Value>, Unavailable> {
    if row["redacted"] == true || row["payload_status"] == "redacted" {
        return Err(Unavailable::Redacted);
    }
    let bytes = bytes.ok_or(Unavailable::Missing)?;
    if row["sha256"]
        .as_str()
        .is_some_and(|hash| !digest(bytes).eq_ignore_ascii_case(hash))
    {
        return Err(Unavailable::HashMismatch);
    }
    if kind == "retrieval" {
        std::str::from_utf8(bytes).map_err(|_| Unavailable::Malformed)?;
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Unavailable::Malformed)?;
    if !value.is_object() || (kind == "request_start" && !value["messages"].is_array()) {
        return Err(Unavailable::Malformed);
    }
    Ok(Some(value))
}
