//! Interactive application integration for the local IPC dispatcher.
//!
//! `AppIpc` owns the server endpoint and its bounded dispatcher. Only the
//! application event-loop thread calls [`AppIpc::dispatch_pending`], which
//! performs terminal operations through `App`'s existing access methods.
//! Transport workers never access `App`, `Workspace` or emulator state.

#[cfg(test)]
use std::path::Path;
use std::time::Duration;

use super::discovery::DiscoveredInstance;
use super::identity::InstanceId;
use super::protocol::{Operation, OperationResult, MAX_PENDING_REQUESTS};
use super::server::{PendingOperation, ServerDispatcher, ServerError, TerminalServer};
use crate::{App, PendingTerminalInput, TerminalAccessError, TerminalInputReceipt};

/// Small idle poll bound while the endpoint is active. Existing terminal
/// polling already uses 16 ms; applications with no terminals or timers are
/// clamped to the same bound so requests are serviced promptly without a new
/// wake primitive.
pub const APP_IPC_POLL_INTERVAL: Duration = Duration::from_millis(16);

/// Maximum requests handled in one event-loop iteration so a burst cannot
/// starve input or rendering. Remaining work runs on the next iteration with
/// a zero poll timeout.
pub const MAX_DISPATCH_PER_ITERATION: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DispatchReport {
    /// Requests that reached a response attempt on this iteration.
    pub handled: usize,
    /// True when the per-iteration bound was reached; callers should not block
    /// the next input poll.
    pub saturated: bool,
}

struct AppPendingInput {
    pending: PendingOperation,
    input: PendingTerminalInput,
}

pub struct AppIpc {
    server: Option<TerminalServer>,
    dispatcher: ServerDispatcher,
    instance_id: InstanceId,
    pending_inputs: Vec<AppPendingInput>,
}

impl AppIpc {
    pub fn start() -> Result<Self, ServerError> {
        let (server, dispatcher) = TerminalServer::start()?;
        let instance_id = server
            .instance_id()
            .expect("new terminal server has an instance id")
            .clone();
        Ok(Self {
            server: Some(server),
            dispatcher,
            instance_id,
            pending_inputs: Vec::new(),
        })
    }

    #[cfg(test)]
    pub(crate) fn start_in(root: &Path) -> Result<Self, ServerError> {
        let (server, dispatcher) = TerminalServer::start_in(root)?;
        let instance_id = server
            .instance_id()
            .expect("new terminal server has an instance id")
            .clone();
        Ok(Self {
            server: Some(server),
            dispatcher,
            instance_id,
            pending_inputs: Vec::new(),
        })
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

    pub fn poll_interval(&self) -> Duration {
        APP_IPC_POLL_INTERVAL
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

    /// Process a bounded batch of pending requests on the owning application
    /// thread and poll in-flight input completions without blocking. Request
    /// replies are non-blocking; expired or cancelled requests are skipped.
    pub fn dispatch_pending(&mut self, app: &mut App) -> DispatchReport {
        let mut handled = self.poll_pending_inputs();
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
                _ => {
                    let result = execute(app, &self.instance_id, &pending);
                    handled += 1;
                    let _ = pending.respond(result);
                }
            }
        }
        handled += self.poll_pending_inputs();
        DispatchReport {
            handled,
            saturated: attempted == MAX_DISPATCH_PER_ITERATION,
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
    }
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
        Operation::List => Ok(OperationResult::List(app.list_terminals())),
        Operation::Capture { terminal } => {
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
    }
}
