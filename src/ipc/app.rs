//! Interactive application integration for the local IPC dispatcher.
//!
//! `AppIpc` owns the server endpoint and its bounded dispatcher. Only the
//! application event-loop thread calls [`AppIpc::dispatch_pending`], which
//! performs terminal operations through `App`'s existing access methods.
//! Transport workers never access `App`, `Workspace` or emulator state.

#[cfg(test)]
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::attach::{self, AttachMessage};
use super::discovery::DiscoveredInstance;
use super::frames::FrameSubscriptions;
use super::identity::InstanceId;
use super::protocol::{
    access_error_to_wire, Operation, OperationResult, TerminalEventPayload, WireError,
    WireErrorCode, MAX_PENDING_REQUESTS,
};
use super::server::{PendingOperation, ServerDispatcher, ServerError, TerminalServer};
use super::workspace;
use crate::{
    App, PendingTerminalInput, ShellId, TerminalAccessError, TerminalEventKind,
    TerminalInputOutcome, TerminalInputReceipt,
};

/// Small idle poll bound while the endpoint is active. Existing terminal
/// polling already uses 16 ms; applications with no terminals or timers are
/// clamped to the same bound so requests are serviced promptly without a new
/// wake primitive.
pub const APP_IPC_POLL_INTERVAL: Duration = Duration::from_millis(16);

/// Per-iteration limit for ordinary requests and, independently, attach
/// events. Remaining work runs on the next iteration with a zero poll timeout.
pub const MAX_DISPATCH_PER_ITERATION: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DispatchReport {
    /// Requests that reached a response attempt on this iteration.
    pub handled: usize,
    /// True when the per-iteration bound was reached; callers should not block
    /// the next input poll.
    pub saturated: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceRenderReport {
    /// The viewer still has queued input for a later iteration.
    pub more_pending: bool,
    /// At least one viewer input was consumed on this iteration.
    pub handled_input: bool,
}

struct AppPendingInput {
    pending: PendingOperation,
    input: PendingTerminalInput,
}

pub struct AppIpc {
    server: Option<TerminalServer>,
    dispatcher: ServerDispatcher,
    instance_id: InstanceId,
    server_started_at: Instant,
    pending_inputs: Vec<AppPendingInput>,
    frames: Option<FrameSubscriptions>,
    workspace: workspace::Renderer,
    shutdown_layout: Option<String>,
}

impl AppIpc {
    pub fn start() -> Result<Self, ServerError> {
        let (server, dispatcher) = TerminalServer::start()?;
        Self::from_server(server, dispatcher)
    }

    pub fn start_headless() -> Result<Self, ServerError> {
        let (server, dispatcher) = TerminalServer::start_headless()?;
        Self::from_server(server, dispatcher)
    }

    fn from_server(
        server: TerminalServer,
        dispatcher: ServerDispatcher,
    ) -> Result<Self, ServerError> {
        let instance_id = server
            .instance_id()
            .expect("new terminal server has an instance id")
            .clone();
        Ok(Self {
            server: Some(server),
            dispatcher,
            instance_id,
            server_started_at: Instant::now(),
            pending_inputs: Vec::new(),
            frames: None,
            workspace: workspace::Renderer::default(),
            shutdown_layout: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn start_in(root: &Path) -> Result<Self, ServerError> {
        let (server, dispatcher) = TerminalServer::start_in(root)?;
        Self::from_server(server, dispatcher)
    }

    #[cfg(test)]
    pub(crate) fn start_headless_in(root: &Path) -> Result<Self, ServerError> {
        let (server, dispatcher) = TerminalServer::start_headless_in(root)?;
        Self::from_server(server, dispatcher)
    }

    pub fn instance_id(&self) -> &InstanceId {
        &self.instance_id
    }

    pub fn instance(&self) -> Option<&DiscoveredInstance> {
        self.server.as_ref().and_then(TerminalServer::instance)
    }

    pub fn is_active(&self) -> bool {
        self.server.is_some()
    }

    #[cfg(test)]
    pub(crate) fn active_subscriber_count(&self) -> usize {
        self.server
            .as_ref()
            .map_or(0, TerminalServer::active_subscriber_count)
    }

    #[cfg(test)]
    pub(super) fn server(&self) -> &TerminalServer {
        self.server.as_ref().expect("active test server")
    }

    #[cfg(test)]
    pub(crate) fn produced_frames(&self) -> usize {
        self.frames.as_ref().map_or(0, FrameSubscriptions::produced)
    }

    #[cfg(test)]
    pub(crate) fn start_in_with_connection_deadline(
        root: &Path,
        connection_deadline: Duration,
    ) -> Result<Self, ServerError> {
        let limits = super::server::ServerLimits {
            connection_deadline,
            ..super::server::ServerLimits::default()
        };
        let (server, dispatcher) = TerminalServer::start_in_with_limits(root, limits)?;
        Self::from_server(server, dispatcher)
    }

    pub fn is_headless(&self) -> bool {
        self.server.as_ref().is_some_and(|server| {
            server
                .descriptor()
                .is_some_and(|descriptor| descriptor.headless)
        })
    }

    pub fn poll_interval(&self) -> Duration {
        APP_IPC_POLL_INTERVAL
    }

    fn flush_terminal_events(&mut self, app: &mut App) {
        app.collect_terminal_events();
        let events = app.take_terminal_events();
        if events.is_empty() {
            return;
        }
        let Some(server) = self.server.as_ref() else {
            return;
        };
        for event in events {
            if event.at < self.server_started_at {
                continue;
            }
            if let Some(frames) = &mut self.frames {
                frames.observe(&event.kind);
            }
            let payload = match event.kind {
                TerminalEventKind::Created(summary) => TerminalEventPayload::Created { summary },
                TerminalEventKind::Exited { id, exit } => TerminalEventPayload::Exited { id, exit },
                TerminalEventKind::Removed { id, reason } => {
                    TerminalEventPayload::Removed { id, reason }
                }
            };
            server.publish_terminal_event(payload);
        }
    }

    fn drain_subscriptions(&mut self, app: &mut App) {
        self.flush_terminal_events(app);
        while let Some(pending) = self.dispatcher.try_recv_subscription() {
            if let Some(server) = self.server.as_ref() {
                let Some(terminal) = pending.terminal() else {
                    server.register_subscription(pending, app.list_terminals());
                    continue;
                };
                let id = terminal.shell_id();
                let source = match app.terminal_frame_source(id) {
                    Ok(source) => source,
                    Err(error) => {
                        server.reject_subscription(pending, access_error_to_wire(error));
                        continue;
                    }
                };
                let summary = app
                    .list_terminals()
                    .into_iter()
                    .find(|summary| summary.id == id)
                    .expect("frame source belongs to an existing terminal");
                if self.frames.is_none() {
                    match FrameSubscriptions::start(self.instance_id.clone(), self.is_headless()) {
                        Ok(frames) => self.frames = Some(frames),
                        Err(error) => {
                            server.reject_subscription(
                                pending,
                                WireError::new(
                                    WireErrorCode::Internal,
                                    format!("cannot start frame producer: {error}"),
                                ),
                            );
                            continue;
                        }
                    }
                }
                let sizing = pending.is_attach().then(|| {
                    app.ws
                        .shells
                        .get_mut(&id)
                        .expect("frame source exists")
                        .attach_sizing()
                });
                if let Some(sink) = server.register_frame_subscription(pending, sizing) {
                    self.frames
                        .as_mut()
                        .unwrap()
                        .register(summary, source, sink);
                }
            }
        }
    }

    /// Offer the current tick to the frame producer. A newer tick replaces any
    /// tick the worker has yet to start.
    pub fn publish_terminal_frames(&mut self, app: &App) {
        if let Some(frames) = &mut self.frames {
            frames.tick(app, false);
        }
    }

    /// Render work triggered by headless dispatch, tick, or viewer controls.
    pub fn render_workspace(&mut self, app: &mut App, dirty: bool) -> WorkspaceRenderReport {
        if let Some(viewer) = self
            .server
            .as_ref()
            .and_then(|server| server.workspace_viewer(false))
        {
            let activity = self.workspace.render(app, &viewer, dirty, false);
            WorkspaceRenderReport {
                more_pending: activity.more_pending,
                handled_input: activity.handled_input,
            }
        } else {
            self.workspace.release_mouse(app);
            WorkspaceRenderReport::default()
        }
    }

    /// Wait up to `timeout` for worker-thread activity (viewer input or
    /// terminal output), so the server loop does not wait for its next poll
    /// tick after a key, drag or shell echo.
    pub fn wait_for_runtime_activity(&self, timeout: Duration) {
        crate::activity::wait_timeout(timeout);
    }

    /// Layout serialized immediately before an IPC stop tore down terminals.
    /// Headless persistence uses it so shutdown cleanup cannot erase the tabs.
    pub fn take_shutdown_layout(&mut self) -> Option<String> {
        self.shutdown_layout.take()
    }

    fn poll_pending_inputs(&mut self) -> usize {
        let mut completed = 0usize;
        let mut index = 0usize;
        while index < self.pending_inputs.len() {
            if let Some(outcome) = self.pending_inputs[index].input.outcome() {
                let entry = self.pending_inputs.remove(index);
                let id = entry.input.id();
                let _ = entry
                    .pending
                    .respond(Ok(OperationResult::Input(TerminalInputReceipt {
                        id,
                        outcome,
                    })));
                completed += 1;
                continue;
            }
            if self.pending_inputs[index].pending.is_cancelled()
                || self.pending_inputs[index].pending.is_deadline_expired()
            {
                let entry = self.pending_inputs.remove(index);
                entry.input.cancel();
                completed += 1;
                continue;
            }
            index += 1;
        }
        completed
    }

    /// Resolve every pending input request after terminals have been closed:
    /// queued operations report Cancelled and in-flight operations report
    /// Unknown through the normal structured input receipt path.
    fn resolve_pending_inputs_for_shutdown(&mut self) -> usize {
        let mut completed = self.poll_pending_inputs();
        let remaining = std::mem::take(&mut self.pending_inputs);
        for entry in remaining {
            let id = entry.input.id();
            let outcome = match entry.input.outcome() {
                Some(outcome) => outcome,
                None => {
                    entry.input.cancel();
                    entry
                        .input
                        .outcome()
                        .unwrap_or_else(|| TerminalInputOutcome::Unknown {
                            reason: "terminal input closed during server shutdown".into(),
                        })
                }
            };
            let _ = entry
                .pending
                .respond(Ok(OperationResult::Input(TerminalInputReceipt {
                    id,
                    outcome,
                })));
            completed += 1;
        }
        completed += self.poll_pending_inputs();
        completed
    }

    /// Stop a server instance after gracefully resolving in-flight work:
    /// terminate every owned terminal, resolve pending input receipts, wait
    /// briefly for response frames to be written, and remove the endpoint.
    fn shutdown_stopped(&mut self, app: &mut App) {
        let viewer = self
            .server
            .as_ref()
            .and_then(|server| server.workspace_viewer(true));
        app.set_terminal_removed_events_suppressed(true);
        app.terminate_all_terminals();
        app.set_terminal_removed_events_suppressed(false);
        if let Some(viewer) = viewer {
            self.workspace.render(app, &viewer, true, true);
        }
        self.flush_terminal_events(app);
        if let Some(frames) = &mut self.frames {
            frames.tick(app, true);
        }
        let _ = self.resolve_pending_inputs_for_shutdown();
        if let Some(server) = self.server.as_ref() {
            server.publish_terminal_event(TerminalEventPayload::ServerStopping);
            server.close_subscribers_after_drain();
            let _ = server.wait_for_subscribers(Duration::from_millis(1000));
            let _ = server.wait_for_active_connections(Duration::from_millis(1000));
            server.drain_workspace();
        }
        if let Some(server) = self.server.take() {
            server.shutdown();
        }
        self.frames = None;
    }

    /// Terminate owned terminals, resolve pending input, and stop the endpoint.
    /// Used by headless shutdown signals and by the interactive quit path.
    pub fn shutdown_with_app(&mut self, app: &mut App) {
        self.shutdown_stopped(app);
        for entry in self.pending_inputs.drain(..) {
            entry.input.cancel();
        }
        if let Some(server) = self.server.take() {
            server.shutdown();
        }
    }

    /// Process a bounded batch of pending requests on the owning application
    /// thread and poll in-flight input completions without blocking. Request
    /// replies are non-blocking; expired or cancelled requests are skipped.
    pub fn dispatch_pending(&mut self, app: &mut App) -> DispatchReport {
        self.drain_subscriptions(app);
        let mut handled = self.poll_pending_inputs();
        let mut attach_events = 0;
        while attach_events < MAX_DISPATCH_PER_ITERATION {
            let Some(request) = self.dispatcher.try_recv_attach() else {
                break;
            };
            attach_events += 1;
            if request.active.load(Ordering::Acquire) {
                let result = match app.ws.shells.get_mut(&request.id) {
                    Some(tab) if tab.exit.is_none() => apply_attach_message(tab, request.message),
                    // A concurrent exit/removal is reported by the frame stream.
                    _ => Ok(()),
                };
                let _ = request.reply.try_send(result);
            }
        }
        handled += attach_events;
        let mut attempted = 0usize;
        while attempted < MAX_DISPATCH_PER_ITERATION {
            let Some(pending) = self.dispatcher.try_recv() else {
                break;
            };
            attempted += 1;
            if pending.is_expired() {
                drop(pending);
                continue;
            }
            match pending.operation().clone() {
                Operation::Input { terminal, action } => {
                    if terminal.instance_id() != &self.instance_id {
                        let _ = pending.respond(Err(TerminalAccessError::UnknownTerminal {
                            id: terminal.shell_id(),
                        }));
                        handled += 1;
                        continue;
                    }
                    let id = terminal.shell_id();
                    match app.start_terminal_input(id, action) {
                        Ok(input) => {
                            if self.pending_inputs.len() >= MAX_PENDING_REQUESTS {
                                input.cancel();
                                let _ = pending.respond(Err(TerminalAccessError::InputRejected {
                                    id,
                                    reason: "too many pending terminal input operations".into(),
                                }));
                            } else {
                                self.pending_inputs.push(AppPendingInput { pending, input });
                            }
                        }
                        Err(error) => {
                            let _ = pending.respond(Err(error));
                        }
                    }
                    handled += 1;
                }
                Operation::Stop => {
                    handled += 1;
                    // Acknowledge first so the stop client's connection thread
                    // can write and close its response while cleanup runs.
                    let _ = pending.respond(Ok(OperationResult::Stop));
                    app.quit = true;
                    if self.shutdown_layout.is_none() {
                        self.shutdown_layout = Some(app.layout_preferences());
                    }
                    self.shutdown_stopped(app);
                    attempted = MAX_DISPATCH_PER_ITERATION;
                    break;
                }
                _ => {
                    let result = execute(app, &self.instance_id, &pending);
                    handled += 1;
                    let _ = pending.respond(result);
                }
            }
            self.flush_terminal_events(app);
        }
        self.flush_terminal_events(app);
        handled += self.poll_pending_inputs();
        DispatchReport {
            handled,
            saturated: attempted == MAX_DISPATCH_PER_ITERATION
                || attach_events == MAX_DISPATCH_PER_ITERATION,
        }
    }

    /// Stop the endpoint and release its runtime artifact and threads. Safe to
    /// call more than once and on drop.
    pub fn shutdown(&mut self) {
        for entry in self.pending_inputs.drain(..) {
            entry.input.cancel();
        }
        if let Some(server) = self.server.take() {
            server.shutdown();
        }
        self.frames = None;
    }
}

fn apply_attach_message(
    tab: &mut crate::pty::PtyTab,
    message: AttachMessage,
) -> Result<(), WireError> {
    let result = match message {
        AttachMessage::Key { event } => tab.attach_key(event),
        AttachMessage::Mouse { event } => tab.attach_mouse(event),
        AttachMessage::Paste { text } => tab.attach_paste(&text),
        AttachMessage::Resize { cols, rows } => {
            attach::validate_geometry(cols, rows)?;
            return tab.resize_for_attach(cols, rows).map_err(|error| {
                WireError::new(
                    WireErrorCode::Internal,
                    format!("cannot resize terminal: {error}"),
                )
            });
        }
        AttachMessage::Detach => return Ok(()),
    };
    result.map_err(|error| WireError::new(WireErrorCode::InputRejected, error.reason()))
}

impl Drop for AppIpc {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn execute(
    app: &mut App,
    instance_id: &InstanceId,
    pending: &PendingOperation,
) -> Result<OperationResult, TerminalAccessError> {
    match pending.operation() {
        Operation::List | Operation::ListStatus => Ok(OperationResult::List(app.list_terminals())),
        Operation::Capture { terminal } | Operation::CaptureStatus { terminal } => {
            if terminal.instance_id() != instance_id {
                return Err(TerminalAccessError::UnknownTerminal {
                    id: terminal.shell_id(),
                });
            }
            app.capture_terminal(terminal.shell_id())
                .map(OperationResult::Capture)
        }
        Operation::Input { terminal, .. } => Err(TerminalAccessError::InputRejected {
            id: terminal.shell_id(),
            reason: "input operation requires asynchronous dispatch".into(),
        }),
        Operation::New { options } => app
            .create_terminal(options.clone())
            .map(OperationResult::New),
        Operation::Kill { terminal } => {
            if terminal.instance_id() != instance_id {
                return Err(TerminalAccessError::UnknownTerminal {
                    id: terminal.shell_id(),
                });
            }
            app.kill_terminal(terminal.shell_id())
                .map(OperationResult::Kill)
        }
        Operation::Resize {
            terminal,
            columns,
            rows,
        } => {
            if terminal.instance_id() != instance_id {
                return Err(TerminalAccessError::UnknownTerminal {
                    id: terminal.shell_id(),
                });
            }
            app.resize_terminal(terminal.shell_id(), *columns, *rows)
                .map(OperationResult::Resize)
        }
        Operation::Recording { terminal } => {
            if terminal.instance_id() != instance_id {
                return Err(TerminalAccessError::UnknownTerminal {
                    id: terminal.shell_id(),
                });
            }
            app.recording_terminal(terminal.shell_id())
                .map(OperationResult::Recording)
        }
        Operation::Stop => Ok(OperationResult::Stop),
        Operation::Subscribe
        | Operation::SubscribeFrames { .. }
        | Operation::Attach { .. }
        | Operation::AttachWorkspace { .. } => Err(TerminalAccessError::InputRejected {
            id: ShellId::parse_decimal("0").expect("valid shell id"),
            reason: "subscribe operation requires a subscription stream".into(),
        }),
    }
}
