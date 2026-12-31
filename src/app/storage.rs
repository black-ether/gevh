//! Data & Storage settings state, background inspection and cleanup actions.
//!
//! Filesystem accounting and cleanup always run on worker threads; input and
//! rendering only read state, start work, or poll the result channels.

use super::*;
use crate::storage::{CleanupPreview, CleanupReport, StorageReport, StorageRoots};
use std::sync::mpsc::{self, TryRecvError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StorageScanState {
    Idle,
    Scanning,
    Ready(Box<StorageReport>),
    Failed(String),
}

pub(crate) struct StoragePageState {
    pub(crate) scan: StorageScanState,
    pub(crate) confirming: Option<CleanupPreview>,
    pub(crate) cleaning: bool,
    pub(crate) last_cleanup: Option<CleanupReport>,
    pub(crate) message: Option<String>,
    scan_rx: Option<mpsc::Receiver<StorageReport>>,
    clean_rx: Option<mpsc::Receiver<CleanupReport>>,
}

impl Default for StoragePageState {
    fn default() -> Self {
        Self {
            scan: StorageScanState::Idle,
            confirming: None,
            cleaning: false,
            last_cleanup: None,
            message: None,
            scan_rx: None,
            clean_rx: None,
        }
    }
}

impl StoragePageState {
    pub(crate) fn busy(&self) -> bool {
        matches!(self.scan, StorageScanState::Scanning) || self.cleaning
    }
}

impl App {
    pub(crate) fn change_settings_page(&mut self, next: SettingsPage) {
        let previous = self.settings_page;
        if previous == next {
            return;
        }
        self.settings_page = next;
        self.border_color_edit = None;
        if next == SettingsPage::DataStorage {
            self.storage_page_opened();
        } else if previous == SettingsPage::DataStorage {
            self.storage_page.confirming = None;
        }
    }

    /// Called when the Data & Storage settings page becomes visible.
    pub(crate) fn storage_page_opened(&mut self) {
        self.storage_page.confirming = None;
        self.storage_page.message = None;
        self.refresh_storage_page();
    }

    /// Start an asynchronous storage scan. No filesystem inspection runs on
    /// the caller's (input/rendering) thread.
    pub(crate) fn refresh_storage_page(&mut self) {
        if self.storage_page.cleaning {
            self.storage_page.message = Some("Clean Data is still running".into());
            return;
        }
        if matches!(self.storage_page.scan, StorageScanState::Scanning) {
            return;
        }
        let roots = self.storage_roots_override.clone();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("storage-scan".into())
            .spawn(move || {
                let roots = roots.unwrap_or_else(StorageRoots::resolve);
                let _ = tx.send(crate::storage::scan_storage(&roots));
            });
        match spawned {
            Ok(_) => {
                self.storage_page.scan = StorageScanState::Scanning;
                self.storage_page.scan_rx = Some(rx);
                self.storage_page.confirming = None;
                self.storage_page.message = None;
            }
            Err(error) => {
                let message = format!("cannot start storage scan: {error}");
                self.storage_page.scan = StorageScanState::Failed(message.clone());
                self.storage_page.message = Some(message);
            }
        }
    }

    pub(crate) fn poll_storage(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = self.storage_page.scan_rx.take() {
            match rx.try_recv() {
                Ok(report) => {
                    self.storage_page.scan = StorageScanState::Ready(Box::new(report));
                    changed = true;
                }
                Err(TryRecvError::Empty) => {
                    self.storage_page.scan_rx = Some(rx);
                }
                Err(TryRecvError::Disconnected) => {
                    self.storage_page.scan =
                        StorageScanState::Failed("storage scan stopped unexpectedly".into());
                    changed = true;
                }
            }
        }
        if let Some(rx) = self.storage_page.clean_rx.take() {
            match rx.try_recv() {
                Ok(report) => {
                    self.storage_page.cleaning = false;
                    self.storage_page.confirming = None;
                    self.apply_cleanup_report(report);
                    changed = true;
                }
                Err(TryRecvError::Empty) => {
                    self.storage_page.clean_rx = Some(rx);
                }
                Err(TryRecvError::Disconnected) => {
                    self.storage_page.cleaning = false;
                    self.storage_page.confirming = None;
                    self.storage_page.message =
                        Some("Clean Data failed: cleanup worker stopped unexpectedly".into());
                    changed = true;
                }
            }
        }
        changed
    }

    fn apply_cleanup_report(&mut self, report: CleanupReport) {
        if let StorageScanState::Ready(storage) = &mut self.storage_page.scan {
            storage.gevh_scratch.usage.bytes = storage
                .gevh_scratch
                .usage
                .bytes
                .saturating_sub(report.reclaimed_bytes);
            storage.preview = CleanupPreview {
                candidates: 0,
                bytes: 0,
                skipped: report.skipped,
                errors: report.errors.clone(),
            };
        }
        self.storage_page.last_cleanup = Some(report);
        self.storage_page.message = None;
    }

    /// Preview reclaimable storage and open the confirmation prompt. Deletion
    /// does not begin until the user confirms.
    pub(crate) fn request_storage_clean(&mut self) {
        if self.storage_page.cleaning {
            return;
        }
        match &self.storage_page.scan {
            StorageScanState::Ready(report) if report.preview.candidates > 0 => {
                self.storage_page.confirming = Some(report.preview.clone());
                self.storage_page.message = None;
            }
            StorageScanState::Ready(_) => {
                self.storage_page.confirming = None;
                self.storage_page.message = Some("No reclaimable gevh scratch artifacts".into());
            }
            StorageScanState::Scanning => {
                self.storage_page.message = Some("Storage scan is still running".into());
            }
            StorageScanState::Idle | StorageScanState::Failed(_) => {
                self.refresh_storage_page();
            }
        }
    }

    pub(crate) fn confirm_storage_clean(&mut self) {
        if self.storage_page.cleaning || self.storage_page.confirming.take().is_none() {
            return;
        }
        let roots = match &self.storage_page.scan {
            StorageScanState::Ready(report) => Some(report.roots.clone()),
            _ => None,
        };
        let Some(roots) = roots else {
            self.storage_page.message = Some("Storage data is unavailable".into());
            return;
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("storage-clean".into())
            .spawn(move || {
                let _ = tx.send(crate::storage::clean_inactive_artifacts(&roots));
            });
        match spawned {
            Ok(_) => {
                self.storage_page.cleaning = true;
                self.storage_page.clean_rx = Some(rx);
                self.storage_page.message = None;
            }
            Err(error) => {
                self.storage_page.cleaning = false;
                self.storage_page.message = Some(format!("Clean Data could not start: {error}"));
            }
        }
    }

    pub(crate) fn cancel_storage_clean(&mut self) {
        self.storage_page.confirming = None;
        self.storage_page.message = None;
    }

    pub(crate) fn handle_storage_key(&mut self, key: KeyEvent) -> bool {
        if self.storage_page.confirming.is_some() {
            match (key.code, key.modifiers) {
                (KeyCode::Enter | KeyCode::Char('y' | 'Y'), KeyModifiers::NONE) => {
                    self.confirm_storage_clean();
                }
                (KeyCode::Esc | KeyCode::Char('n' | 'N'), KeyModifiers::NONE) => {
                    self.cancel_storage_clean();
                }
                _ => {}
            }
            return true;
        }
        match (key.code, key.modifiers) {
            (KeyCode::Esc, KeyModifiers::NONE) => false,
            (KeyCode::Char('r' | 'R'), KeyModifiers::NONE) => {
                self.refresh_storage_page();
                true
            }
            (KeyCode::Char('c' | 'C'), KeyModifiers::NONE) => {
                self.request_storage_clean();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn handle_storage_mouse(&mut self, m: MouseEvent) {
        if m.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let point = (m.column, m.row).into();
        let Some((button, _)) = self
            .hits
            .storage_buttons
            .iter()
            .find(|(_, rect)| rect.contains(point))
            .copied()
        else {
            return;
        };
        match button {
            StorageButton::Refresh => self.refresh_storage_page(),
            StorageButton::Clean => self.request_storage_clean(),
            StorageButton::Confirm => self.confirm_storage_clean(),
            StorageButton::Cancel => self.cancel_storage_clean(),
        }
    }
}
