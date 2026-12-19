//! Playback transport and seek/reset coordination.
//!
//! Restart, seek inside the same recording, and attaching a replacement reset
//! inspection state differently: restart drops the session's bound views'
//! selection, scroll, pan, anchor and geometry while keeping brick size and
//! pins; a seek preserves Follow and surviving identities and clamps an
//! unavailable selection into the revealed prefix; a replacement resets only
//! that session's views through `SessionView::reset_for_replacement`.

use super::*;

pub(super) struct TimelineDrag {
    pub(super) track: Rect,
    pub(super) total: Duration,
    pub(super) target: Duration,
}

impl TimelineDrag {
    pub(super) fn update(&mut self, column: u16) {
        let span = u128::from(self.track.width - 1);
        let offset = u128::from(column.saturating_sub(self.track.x)).min(span);
        let nanos = (self.total.as_nanos() * offset + span / 2) / span;
        self.target = Duration::new(
            (nanos / 1_000_000_000) as u64,
            (nanos % 1_000_000_000) as u32,
        );
    }
}

impl App {
    pub fn playback_control(&mut self, action: PlaybackAction) {
        self.control_at(action, Instant::now());
    }

    pub(super) fn control_at(&mut self, action: PlaybackAction, now: Instant) {
        let Some(player) = self.playback() else {
            return;
        };
        let Some(session) = self.ws.playback_id() else {
            return;
        };
        if player.restarting(action) {
            self.clear_text_selection();
            // Restarting the recording drops only the views bound to that session.
            for id in self.win.views.ids().collect::<Vec<_>>() {
                if self.win.views.get(id).session == Some(session) {
                    self.win.views.get_mut(id).reset_for_replacement(false);
                }
            }
            self.context_drag = None;
            self.hits.blocks.clear();
        } else {
            self.advance_playback(now);
            if self.playback().is_some_and(|p| p.restarting(action)) {
                return; // The pause click coincided with EOF.
            }
        }
        self.ws
            .get_mut(session)
            .expect("the recorded session exists")
            .recorded_mut()
            .unwrap()
            .control(action, now);
        self.advance_playback(now);
    }

    pub(crate) fn timeline_preview(&self) -> Option<Duration> {
        self.timeline_drag.as_ref().map(|drag| drag.target)
    }

    pub(super) fn seek(&mut self, target: Duration) {
        let Some(session) = self.ws.playback_id() else {
            return;
        };
        // Capture every mode's selection before the projection is replaced: slot
        // indices are only meaningful against the projection they were read from.
        struct ModeSelection {
            mode: WallMode,
            previous: Option<usize>,
        }
        struct ViewSelections {
            view_id: SessionViewId,
            modes: Vec<ModeSelection>,
        }
        let before: Vec<ViewSelections> = self
            .win
            .views
            .ids()
            .filter(|&id| self.win.views.get(id).session == Some(session))
            .map(|id| {
                let view = self.win.views.get(id);
                ViewSelections {
                    view_id: id,
                    modes: WallMode::ALL
                        .into_iter()
                        .map(|mode| ModeSelection {
                            mode,
                            previous: view.state(mode).sel,
                        })
                        .collect(),
                }
            })
            .collect();
        self.ws
            .get_mut(session)
            .expect("the recorded session exists")
            .recorded_mut()
            .unwrap()
            .seek(target);
        self.playback_frame = None;
        self.sync_session(session);
        // Preserve surviving identities in every mode. Only the displayed mode's
        // manual selection falls back to a nearby slot. Pins wait for their exact
        // identity.
        for view_before in before {
            let view_id = view_before.view_id;
            let current_mode = self.win.views.get(view_id).mode;
            for selection in view_before.modes {
                let mode = selection.mode;
                let slots = self.mode_slots(self.win.views.get(view_id), mode);
                let anchor_alive = self
                    .win
                    .views
                    .get(view_id)
                    .state(mode)
                    .wall_anchor
                    .as_ref()
                    .is_none_or(|(target, _)| {
                        target.session == session && self.slot_in_wall(target, mode).is_some()
                    });
                let is_current = mode == current_mode;
                let state = self.win.views.get_mut(view_id).state_mut(mode);
                if is_current && state.sel.is_none() && slots > 0 {
                    state.sel = selection.previous.map(|i| i.min(slots - 1));
                }
                if !anchor_alive {
                    state.wall_anchor = None;
                    if !is_current {
                        state.scroll = 0;
                    }
                }
                state.reveal_mapped = false;
                state.flow = Flow::default();
            }
        }
        self.hits.blocks.clear();
        self.hits.file_links.clear();
        self.hits.text_areas.clear();
        for id in self.win.views.ids().collect::<Vec<_>>() {
            if self.win.views.get(id).session == Some(session) {
                self.refresh_view_geometry(id);
            }
        }
    }

    pub(super) fn advance_playback(&mut self, now: Instant) -> bool {
        if self.timeline_drag.is_some() {
            return false;
        }
        let Some(session) = self.ws.playback_id() else {
            return false;
        };
        let advanced = self
            .ws
            .get_mut(session)
            .and_then(|record| record.recorded_mut())
            .is_some_and(|recorded| recorded.advance(now));
        if advanced {
            self.sync_session(session);
            true
        } else {
            self.playback_frame.is_some_and(|deadline| now >= deadline)
                && self.playback().is_some_and(Playback::playing)
        }
    }
}
