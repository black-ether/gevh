//! Terminal recording settings, retention trigger and shutdown helpers.

use super::*;
use crate::pty::retention::{cleanup_old_recordings, RetentionReport};
use crate::pty::CaptureOptions;
use std::collections::BTreeSet;
use std::sync::mpsc::{self, TryRecvError};
use std::time::SystemTime;

impl App {
    pub(crate) fn terminal_recording_capture(&self) -> CaptureOptions {
        CaptureOptions {
            input: self.record_terminal_input,
            output: self.record_terminal_output,
        }
    }

    pub(crate) fn set_terminal_input_recording(&mut self, enabled: bool) {
        if self.record_terminal_input == enabled {
            return;
        }
        self.record_terminal_input = enabled;
        self.apply_terminal_recording_settings();
    }

    pub(crate) fn set_terminal_output_recording(&mut self, enabled: bool) {
        if self.record_terminal_output == enabled {
            return;
        }
        self.record_terminal_output = enabled;
        self.apply_terminal_recording_settings();
    }

    /// Push the current capture preferences to every live terminal, attached
    /// or detached, without touching process or recording identity.
    pub(crate) fn apply_terminal_recording_settings(&self) {
        let capture = self.terminal_recording_capture();
        for tab in self.ws.shells.values() {
            tab.set_recording_capture(capture);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_recording_directory_override(&mut self, directory: std::path::PathBuf) {
        self.recording_directory_override = Some(directory);
    }

    /// Surface one new recorder failure/incompleteness notice per terminal.
    pub(crate) fn poll_recording_feedback(&mut self) {
        if self.feedback.is_some() {
            return;
        }
        for tab in self.ws.shells.values_mut() {
            if let Some(message) = tab.take_recording_feedback() {
                self.feedback = Some(message);
                return;
            }
            if let Some(message) = tab.take_input_feedback() {
                self.feedback = Some(message);
                return;
            }
        }
    }

    /// Poll a background retention cleanup and start one when the quit
    /// confirmation appears. The guard makes repeated renders and ticks during
    /// the same confirmation appearance idempotent.
    pub(crate) fn poll_quit_retention(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = self.retention_rx.take() {
            match rx.try_recv() {
                Ok(report) => {
                    if let Some(message) = report.feedback() {
                        self.feedback = Some(message);
                        changed = true;
                    }
                    self.last_retention_report = Some(report);
                }
                Err(TryRecvError::Empty) => self.retention_rx = Some(rx),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        if !self.confirm_quit {
            self.quit_retention_triggered = false;
            return changed;
        }
        if self.quit_retention_triggered {
            return changed;
        }
        self.quit_retention_triggered = true;
        let directory = self
            .recording_directory_override
            .clone()
            .or_else(crate::pty::recording::terminal_recordings_dir);
        let active: BTreeSet<std::path::PathBuf> = self
            .ws
            .shells
            .values()
            .filter_map(|tab| tab.recording_path())
            .collect();
        let (tx, rx) = mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("terminal-recording-retention".into())
            .spawn(move || {
                let report = match directory {
                    Some(directory) => {
                        cleanup_old_recordings(&directory, SystemTime::now(), &active)
                    }
                    None => {
                        let mut report = RetentionReport::default();
                        report
                            .errors
                            .push("cannot resolve terminal recordings directory".into());
                        report
                    }
                };
                let _ = tx.send(report);
            });
        match spawn {
            Ok(_) => self.retention_rx = Some(rx),
            Err(error) => {
                self.quit_retention_triggered = false;
                self.feedback = Some(format!("Retention cleanup could not start: {error}"));
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn request_quit_confirmation(&mut self) {
        self.confirm_quit = true;
        self.quit_focus = QuitChoice::Detach;
    }

    /// Consume a Detach choice from the quit popup. A workspace host turns
    /// this into viewer detachment; a local window exits instead.
    pub fn take_detach_request(&mut self) -> bool {
        std::mem::take(&mut self.detach_requested)
    }

    pub(crate) fn cancel_quit_confirmation(&mut self) {
        self.confirm_quit = false;
        self.quit_focus = QuitChoice::Detach;
        self.pending_discard = None;
        self.note_conflict = None;
        self.quit_retention_triggered = false;
        self.quit_after_save_failure = false;
    }

    pub(crate) fn respond_quit_choice(&mut self, choice: QuitChoice) {
        match choice {
            QuitChoice::Cancel => self.cancel_quit_confirmation(),
            QuitChoice::Detach => {
                self.cancel_quit_confirmation();
                self.detach_requested = true;
            }
            QuitChoice::Close => {
                self.quit_focus = QuitChoice::Close;
                self.accept_quit_confirmation();
                if self.confirm_quit {
                    self.quit_focus = QuitChoice::Close;
                }
            }
        }
    }

    pub(crate) fn handle_quit_key(&mut self, key: KeyEvent) -> bool {
        if !self.confirm_quit {
            return false;
        }
        match (key.code, key.modifiers) {
            (KeyCode::Esc | KeyCode::Char('n' | 'N'), KeyModifiers::NONE) => {
                self.cancel_quit_confirmation();
            }
            (KeyCode::Char('y' | 'Y'), KeyModifiers::NONE) => {
                self.respond_quit_choice(QuitChoice::Close);
            }
            (KeyCode::Char('d' | 'D'), KeyModifiers::NONE) => {
                self.respond_quit_choice(QuitChoice::Detach);
            }
            (KeyCode::Char('c' | 'C'), KeyModifiers::NONE) => {
                self.respond_quit_choice(QuitChoice::Close);
            }
            (KeyCode::Left | KeyCode::BackTab, _) => {
                self.quit_focus = self.quit_focus.previous();
            }
            (KeyCode::Right | KeyCode::Tab, _) => {
                self.quit_focus = self.quit_focus.next();
            }
            (KeyCode::Enter, KeyModifiers::NONE) => {
                self.respond_quit_choice(self.quit_focus);
            }
            _ => {}
        }
        true
    }

    pub(crate) fn handle_quit_mouse(&mut self, m: MouseEvent) -> bool {
        if !self.confirm_quit {
            return false;
        }
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let point = (m.column, m.row).into();
            if let Some(&(choice, _)) = self
                .hits
                .quit_buttons
                .iter()
                .find(|(_, rect)| rect.contains(point))
            {
                self.respond_quit_choice(choice);
            }
        }
        true
    }

    /// Accepting application exit flushes pending note saves first. If a save
    /// fails the documents stay in memory and the user must confirm again to
    /// discard them explicitly.
    pub(crate) fn accept_quit_confirmation(&mut self) {
        self.accept_quit_confirmation_with(&NoteDiscardSet::new());
    }

    pub(crate) fn accept_quit_confirmation_with(&mut self, discarded: &NoteDiscardSet) {
        if !self.quit_after_save_failure {
            match self.flush_all_notes_checked_with(discarded) {
                Ok(()) => {}
                Err((tab, NoteSaveError::Conflict { kind, disk, .. })) => {
                    self.confirm_quit = true;
                    self.quit_focus = QuitChoice::Close;
                    self.open_note_conflict(
                        tab,
                        kind,
                        disk,
                        Some(NoteConflictContinuation::new(
                            NoteConflictAction::Quit,
                            discarded,
                        )),
                    );
                    return;
                }
                Err((_, error)) => {
                    self.quit_after_save_failure = true;
                    self.confirm_quit = true;
                    self.quit_focus = QuitChoice::Close;
                    self.feedback = Some(format!(
                        "Cannot save notes at quit · {} · confirm quit again to discard",
                        error.message()
                    ));
                    return;
                }
            }
        }
        self.quit_after_save_failure = false;
        self.confirm_quit = false;
        self.quit_retention_triggered = false;
        self.loader.cancel_all();
        let shells: Vec<ShellId> = self.ws.shells.keys().copied().collect();
        for shell in shells {
            self.terminate_terminal(shell);
        }
        self.quit = true;
    }
}
