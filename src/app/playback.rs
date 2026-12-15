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
        // Capture each bound view's selection before the projection is replaced: the
        // slot index is only meaningful against the projection it was read from.
        let before: Vec<(SessionViewId, Option<usize>)> = self
            .win
            .views
            .ids()
            .filter(|&id| self.win.views.get(id).session == Some(session))
            .map(|id| (id, self.win.views.get(id).sel))
            .collect();
        self.ws
            .get_mut(session)
            .expect("the recorded session exists")
            .recorded_mut()
            .unwrap()
            .seek(target);
        self.playback_frame = None;
        self.sync_session(session);
        // Preserve surviving identities. Only the manual selection can
        // fall back to a nearby slot. Pins wait for their exact identity.
        for (view_id, selected) in before {
            let slots = self.slots(self.win.views.get(view_id));
            let mut selection = self.win.views.get(view_id).sel;
            if selection.is_none() && slots > 0 {
                selection = selected.map(|i| i.min(slots - 1));
            }
            let (anchor_alive, saved_anchor_alive, saved_selected_alive) = {
                let view = self.win.views.get(view_id);
                (
                    view.wall_anchor.as_ref().is_none_or(|(target, _)| {
                        target.session == session
                            && self.slot_in_wall(target, view.in_context).is_some()
                    }),
                    view.other_wall
                        .as_ref()
                        .and_then(|saved| saved.anchor.as_ref())
                        .is_none_or(|(target, _)| {
                            target.session == session
                                && self.slot_in_wall(target, !view.in_context).is_some()
                        }),
                    view.other_wall
                        .as_ref()
                        .and_then(|saved| saved.selected.as_ref())
                        .is_none_or(|target| {
                            target.session == session
                                && self.slot_in_wall(target, !view.in_context).is_some()
                        }),
                )
            };
            let view = self.win.views.get_mut(view_id);
            view.sel = selection;
            if !anchor_alive {
                view.wall_anchor = None;
            }
            if let Some(mut saved) = view.other_wall.take() {
                if !saved_anchor_alive {
                    saved.anchor = None;
                    saved.scroll = 0;
                }
                if !saved_selected_alive {
                    saved.selected = None;
                }
                view.other_wall = Some(saved);
            }
            view.reveal_mapped = false;
            view.flow = Flow::default();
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
