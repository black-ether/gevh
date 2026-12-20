//! Structured composition for continuous Detail Flow mode.
//!
//! The composition reuses the accepted semantic projection and existing Round
//! document builders. It owns only the ordering, stable session-qualified
//! anchors and section-key namespacing; rendering, disclosure and settings
//! remain in the shared document renderer.

use super::document::{self, Document};
use super::Session;

/// Stable document anchor of the neutral session-level beginning document.
pub(crate) fn session_anchor(session_key: &str) -> String {
    format!("flow:{session_key}:session")
}

/// Stable session-qualified document anchor for one Round.
pub(crate) fn round_anchor(session_key: &str, round_id: &str) -> String {
    format!("flow:{session_key}:round:{round_id}")
}

pub(crate) struct FlowRoundDocument {
    pub(crate) anchor: String,
    pub(crate) round_id: String,
    pub(crate) document: Document,
}

pub(crate) struct FlowComposition {
    pub(crate) session_anchor: String,
    pub(crate) session_document: Document,
    pub(crate) rounds: Vec<FlowRoundDocument>,
}

impl FlowComposition {
    pub(crate) fn build(session: &Session, session_key: &str) -> Self {
        let session_anchor = session_anchor(session_key);
        let mut session_document = document::session_overview(session);
        session_document.namespace_section_keys(&session_anchor);
        let mut rounds = Vec::new();
        for round in session.access().rounds() {
            let anchor = round_anchor(session_key, round.id());
            let mut document = document::round(session, &round);
            document.namespace_section_keys(&anchor);
            rounds.push(FlowRoundDocument {
                anchor,
                round_id: round.id().to_owned(),
                document,
            });
        }
        Self {
            session_anchor,
            session_document,
            rounds,
        }
    }
}
