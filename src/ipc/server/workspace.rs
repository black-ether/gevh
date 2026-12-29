//! Workspace admission and duplex transport. The app thread only sees the
//! viewer mailbox, while this writer owns the ordered wire stream and its base.

use serde::Deserialize;

use super::*;
use crate::ipc::attach::IDLE_READ;
use crate::ipc::client::{self, ClientError};
use crate::ipc::workspace::{advance_id, frames, Geometry, Output, Viewer};

const MAX_INPUT_BYTES: usize = 256;

#[derive(Default)]
pub(super) struct ViewerSlot {
    viewer: Weak<Viewer>,
    stopping: bool,
}

impl TerminalServer {
    pub(in crate::ipc) fn workspace_viewer(&self, stopping: bool) -> Option<Arc<Viewer>> {
        let mut slot = self.inner.as_ref()?.context.workspace.lock().unwrap();
        slot.stopping |= stopping;
        slot.viewer.upgrade()
    }
}

pub(super) fn attach(
    context: &Arc<ServerContext>,
    stream: &Arc<dyn LocalStream>,
    stream_id: u64,
    deadline: Instant,
    cols: u16,
    rows: u16,
) -> bool {
    let result = start_viewer(context, stream, stream_id, Geometry { cols, rows });
    if let Err(error) = result {
        send_direct_error(context, stream, error, deadline);
        false
    } else {
        true
    }
}

fn start_viewer(
    context: &Arc<ServerContext>,
    stream: &Arc<dyn LocalStream>,
    stream_id: u64,
    geometry: Geometry,
) -> Result<(), WireError> {
    if !context.headless {
        return Err(WireError::new(
            WireErrorCode::BadRequest,
            "workspace attach requires a headless instance",
        ));
    }
    let mut slot = context.workspace.lock().unwrap();
    if slot.stopping || context.stop.load(Ordering::Acquire) || slot.viewer.upgrade().is_some() {
        return Err(WireError::new(
            WireErrorCode::Busy,
            "workspace already has a viewer or is stopping",
        ));
    }
    let permit = context.try_acquire_subscriber().ok_or_else(|| {
        WireError::new(
            WireErrorCode::Busy,
            "subscriber limit reached; retry when fewer streams are attached",
        )
    })?;
    let registration = StreamRegistration {
        context: Arc::clone(context),
        id: stream_id,
    };
    let viewer = Arc::new(Viewer::new(geometry));
    let writer_viewer = Arc::clone(&viewer);
    let writer_context = Arc::clone(context);
    let writer_stream = Arc::clone(stream);
    context.prune_subscriber_threads();
    let handle = thread::Builder::new()
        .name("gevh-ipc-workspace".into())
        .spawn(move || {
            #[cfg(test)]
            let _thread_guard = ServerThreadGuard::start(writer_context.thread_tracker.clone());
            run_connection(&writer_context, &writer_stream, &writer_viewer, geometry);
            let mut slot = writer_context.workspace.lock().unwrap();
            slot.viewer = Weak::new();
            drop(permit);
            drop(registration);
        })
        .map_err(|error| {
            WireError::new(
                WireErrorCode::Internal,
                format!("cannot start workspace writer: {error}"),
            )
        })?;
    slot.viewer = Arc::downgrade(&viewer);
    context.subscriber_threads.lock().unwrap().push(handle);
    Ok(())
}

fn run_connection(
    context: &ServerContext,
    stream: &Arc<dyn LocalStream>,
    viewer: &Arc<Viewer>,
    size: Geometry,
) {
    let reader_stream = Arc::clone(stream);
    let reader_viewer = Arc::clone(viewer);
    let reader = thread::Builder::new()
        .name("gevh-ipc-workspace-input".into())
        .spawn(move || read_inputs(reader_stream.as_ref(), &reader_viewer));
    let result = match &reader {
        Ok(_) => Writer {
            stream: stream.as_ref(),
            seq: 0,
            effect_id: 0,
        }
        .run(&context.instance_id, viewer, size),
        Err(error) => Err(WireError::new(
            WireErrorCode::Internal,
            format!("cannot start workspace reader: {error}"),
        )),
    };
    if let Err(error) = result {
        send_direct_error(
            context,
            stream,
            error,
            Instant::now() + SUBSCRIBER_WRITE_TIMEOUT,
        );
    }
    viewer.close();
    stream.cancel();
    if let Ok(reader) = reader {
        let _ = reader.join();
    }
}

struct Writer<'a> {
    stream: &'a dyn LocalStream,
    seq: u64,
    effect_id: u64,
}

impl Writer<'_> {
    fn write(&self, body: &[u8]) -> bool {
        protocol::write_frame(
            self.stream,
            body,
            MAX_RESPONSE_FRAME_BYTES,
            Instant::now() + SUBSCRIBER_WRITE_TIMEOUT,
        )
        .is_ok()
    }

    fn run(
        &mut self,
        instance: &InstanceId,
        viewer: &Viewer,
        size: Geometry,
    ) -> Result<(), WireError> {
        if !self.write(&frames::subscribed(1, instance, size)?) {
            return Ok(());
        }
        self.seq = 1;
        let mut base = None;
        loop {
            match viewer.next_output() {
                Output::Render(render) => {
                    let grid = frames::Grid::capture(&render)?;
                    let mut next_seq = self.seq;
                    if let Some(body) =
                        grid.encode(advance_id(&mut next_seq)?, base.as_ref(), &render)?
                    {
                        if !self.write(&body) {
                            return Ok(());
                        }
                        // Only a successfully written grid can become a delta base.
                        self.seq = next_seq;
                        base = Some(grid);
                    }
                    for text in render.effects {
                        let seq = advance_id(&mut self.seq)?;
                        let effect_id = advance_id(&mut self.effect_id)?;
                        let frame_id = base
                            .as_ref()
                            .expect("first render is a keyframe")
                            .frame_id();
                        if !self.write(&frames::clipboard(seq, effect_id, frame_id, &text)?) {
                            return Ok(());
                        }
                    }
                }
                Output::Stopping => {
                    let seq = advance_id(&mut self.seq)?;
                    self.write(&frames::stopping(seq)?);
                    return Ok(());
                }
                Output::Error(error) => return Err(error),
                Output::Closed => return Ok(()),
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Resize {
        cols: u16,
        rows: u16,
    },
    Resync {
        #[serde(rename = "have_frame_id")]
        _have_frame_id: u64,
    },
    Detach,
}

fn read_inputs(stream: &dyn LocalStream, viewer: &Viewer) {
    loop {
        let body = match protocol::read_frame(stream, MAX_INPUT_BYTES, Instant::now() + IDLE_READ) {
            Ok(body) => body,
            Err(error) => {
                if let ClientError::Protocol(error) = client::map_frame_error(error) {
                    viewer.fail(error);
                    return;
                }
                break;
            }
        };
        match serde_json::from_slice(&body) {
            Ok(Input::Resize { cols, rows }) => {
                if let Err(error) = super::attach::validate_geometry(cols, rows) {
                    viewer.fail(error);
                    return;
                }
                viewer.resize(Geometry { cols, rows });
            }
            Ok(Input::Resync { .. }) => viewer.resync(),
            Ok(Input::Detach) => break,
            Err(error) => {
                viewer.fail(WireError::new(
                    WireErrorCode::BadRequest,
                    format!("invalid workspace input: {error}"),
                ));
                return;
            }
        }
    }
    viewer.close();
    stream.cancel();
}
