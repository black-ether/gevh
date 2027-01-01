//! Shared application state and rendering for the interactive demo and headless benchmark.

mod activity;
mod answer;
mod app;
mod app_data;
mod appearance;
mod bsp;
mod changes;
mod context;
mod data;
mod detail_settings;
mod execution;
pub mod export;
mod git_metadata;
mod highlight;
pub mod host_input;
pub mod ipc;
mod layout;
mod metrics;
mod notepad_settings;
mod pty;
mod selection;
mod session_view;
mod shell;
mod shortcuts;
mod storage;
pub mod temp;
mod ui;

pub use app::{
    codex_sessions_dir, pane::Kind as PaneKind, validate_terminal_geometry, App, Glyphs, Mode,
    PendingTerminalInput, SettingsPage, ShellId, TabId, TerminalAccessError, TerminalCapture,
    TerminalCreateOptions, TerminalCreation, TerminalCursor, TerminalDimensions, TerminalEventKind,
    TerminalExit, TerminalInputAction, TerminalInputOutcome, TerminalInputReceipt, TerminalKey,
    TerminalPlacement, TerminalRecording, TerminalRecordingState, TerminalRemovedReason,
    TerminalResize, TerminalScreenRow, TerminalSignal, TerminalStatus, TerminalSummary,
    DEFAULT_TERMINAL_COLUMNS, DEFAULT_TERMINAL_ROWS, MAX_TERMINAL_CELLS, MAX_TERMINAL_COLUMNS,
    MAX_TERMINAL_ROWS,
};
pub use app_data::{
    application_data_paths, preference_candidates, ApplicationDataPaths, PreferenceKind,
};
pub use appearance::{preferences_path, save_preferences};
pub use bsp::Dir;
pub use data::{seed_workspace, seed_workspace_guarded, DemoWorkspace};
pub use layout::Size;
pub use metrics::start as start_metrics;
pub use ui::draw;
pub mod session;
pub use session::playback::PlaybackAction;
