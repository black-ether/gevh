//! Bounded Flow navigation identity over existing per-resource Detail documents.
//!
//! Flow composes presentation only at draw time from the visible per-round
//! documents. It owns stable session-qualified anchors, resource ordering and
//! section-key namespacing; parsing, semantic projection, document builders and
//! disclosure settings remain in their existing owners.

use super::Session;

/// Stable document anchor of the neutral session-level beginning document.
pub(crate) fn session_anchor(session_key: &str) -> String {
    format!("flow:{session_key}:session")
}

/// Stable session-qualified document anchor for one Round.
pub(crate) fn round_anchor(session_key: &str, round_id: &str) -> String {
    format!("flow:{session_key}:round:{round_id}")
}

/// Stable resource identity for a Flow viewport position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FlowPlace {
    Session,
    Round(String),
}

impl Default for FlowPlace {
    fn default() -> Self {
        Self::Session
    }
}

impl FlowPlace {
    pub(crate) fn anchor(&self, session_key: &str) -> String {
        match self {
            Self::Session => session_anchor(session_key),
            Self::Round(id) => round_anchor(session_key, id),
        }
    }

    pub(crate) fn round_id(&self) -> Option<&str> {
        match self {
            Self::Session => None,
            Self::Round(id) => Some(id),
        }
    }
}

fn round_count(session: &Session) -> usize {
    session.semantic_projection().rounds.len()
}

fn round_activity_index(session: &Session, round_index: usize) -> Option<usize> {
    session
        .semantic_projection()
        .rounds
        .get(round_index)
        .map(|round| round.activity_index)
}

fn round_id_at(session: &Session, round_index: usize) -> Option<&str> {
    let activity_index = round_activity_index(session, round_index)?;
    session
        .activities
        .get(activity_index)
        .map(|activity| activity.id.as_str())
}

fn round_index_of(session: &Session, round_id: &str) -> Option<usize> {
    let projection = session.semantic_projection();
    let activity_index = projection.activity_index(round_id)?;
    projection
        .round_by_activity
        .get(activity_index)
        .copied()
        .flatten()
        .filter(|&index| index < projection.rounds.len())
}

/// A Flow place by zero-based position: 0 is the session overview, 1..N are
/// rounds in authoritative order. Does not construct any document.
pub(crate) fn place_at(session: &Session, index: usize) -> Option<FlowPlace> {
    if index == 0 {
        Some(FlowPlace::Session)
    } else {
        round_id_at(session, index - 1).map(|id| FlowPlace::Round(id.to_owned()))
    }
}

/// Validate a place against the current snapshot and return its position.
pub(crate) fn place_index(session: &Session, place: &FlowPlace) -> Option<usize> {
    match place {
        FlowPlace::Session => Some(0),
        FlowPlace::Round(id) => round_index_of(session, id).map(|index| index + 1),
    }
}

pub(crate) fn next_place(session: &Session, place: &FlowPlace) -> Option<FlowPlace> {
    let index = place_index(session, place)?;
    let next = index + 1;
    if next > round_count(session) {
        None
    } else {
        place_at(session, next)
    }
}

pub(crate) fn previous_place(session: &Session, place: &FlowPlace) -> Option<FlowPlace> {
    let index = place_index(session, place)?;
    index
        .checked_sub(1)
        .and_then(|previous| place_at(session, previous))
}

pub(crate) fn last_place(session: &Session) -> FlowPlace {
    let count = round_count(session);
    if count == 0 {
        FlowPlace::Session
    } else {
        place_at(session, count).unwrap_or_default()
    }
}
