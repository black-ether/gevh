//! Tick-driven screen production. The application submits a bounded batch of
//! emulator handles and subscription state. One worker clones and serializes
//! each changed screen once, then offers the same bytes to every writer.

use std::collections::HashMap;
use std::io;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::identity::InstanceId;
use super::protocol::{
    self, WireError, WireErrorCode, WireEventTerminal, WireResponse, MAX_RESPONSE_FRAME_BYTES,
};
use super::server::FrameSink;
use crate::pty::{FrameSnapshotError, TerminalFrameSource};
use crate::{App, ShellId, TerminalEventKind, TerminalExit, TerminalSignal, TerminalSummary};

// Every serialized cell takes at least 56 bytes, without commas. Also cap
// UTF-8 cell text during the clone, before the bounded JSON writer sees it.
const MIN_CELL_BYTES: usize = 56;
pub(super) const MAX_FRAME_CELLS: usize = MAX_RESPONSE_FRAME_BYTES / MIN_CELL_BYTES;
const EXIT_DRAIN_LIMIT: Duration = Duration::from_millis(500);

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ScreenMessage<'a> {
    Subscribed {
        seq: u64,
        terminal: WireEventTerminal,
    },
    Frame {
        seq: u64,
        cols: usize,
        rows: usize,
        cursor: Option<(u16, u16)>,
        scrollback: u16,
        history: u16,
        lines: &'a [Vec<crate::pty::ScreenCell>],
    },
    TerminalExited {
        seq: u64,
        exit_code: u32,
        exit_signal: Option<String>,
    },
    ServerStopping {
        seq: u64,
    },
}

#[derive(Clone)]
struct FrameSubscriber {
    summary: TerminalSummary,
    sink: FrameSink,
}

struct FrameWatch {
    source: TerminalFrameSource,
    subscribers: Vec<FrameSubscriber>,
    exit: Option<(Instant, TerminalExit)>,
    removed: bool,
}

enum FrameEnd {
    Exited(TerminalExit),
    Removed,
    Stopping,
}

struct FrameJob {
    id: ShellId,
    source: TerminalFrameSource,
    subscribers: Vec<FrameSubscriber>,
    end: Option<FrameEnd>,
}

type TickMailbox = Arc<Mutex<Option<Vec<FrameJob>>>>;

pub(super) struct FrameSubscriptions {
    watches: HashMap<ShellId, FrameWatch>,
    mailbox: TickMailbox,
    wake: mpsc::SyncSender<()>,
    #[cfg(test)]
    produced: Arc<std::sync::atomic::AtomicUsize>,
}

impl FrameSubscriptions {
    pub(super) fn start(instance: InstanceId, headless: bool) -> io::Result<Self> {
        let mailbox: TickMailbox = Arc::default();
        let worker_mailbox = Arc::clone(&mailbox);
        let (wake, receiver) = mpsc::sync_channel(1);
        let mut producer = FrameProducer {
            instance,
            headless,
            cached: HashMap::new(),
            #[cfg(test)]
            produced: Arc::default(),
        };
        #[cfg(test)]
        let produced = Arc::clone(&producer.produced);
        thread::Builder::new()
            .name("gevh-ipc-frames".into())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    let jobs = worker_mailbox.lock().unwrap().take();
                    if let Some(jobs) = jobs {
                        producer
                            .cached
                            .retain(|id, _| jobs.iter().any(|job| job.id == *id));
                        for job in jobs {
                            producer.publish(job);
                        }
                    }
                }
            })?;
        Ok(Self {
            watches: HashMap::new(),
            mailbox,
            wake,
            #[cfg(test)]
            produced,
        })
    }

    pub(super) fn register(
        &mut self,
        summary: TerminalSummary,
        source: TerminalFrameSource,
        sink: FrameSink,
    ) {
        let watch = self
            .watches
            .entry(summary.id)
            .or_insert_with(|| FrameWatch {
                source,
                subscribers: Vec::new(),
                exit: summary.exit.clone().map(|exit| (Instant::now(), exit)),
                removed: false,
            });
        watch.subscribers.push(FrameSubscriber { summary, sink });
    }

    pub(super) fn observe(&mut self, event: &TerminalEventKind) {
        match event {
            TerminalEventKind::Exited { id, exit } => {
                if let Some(watch) = self.watches.get_mut(id) {
                    watch
                        .exit
                        .get_or_insert_with(|| (Instant::now(), exit.clone()));
                }
            }
            TerminalEventKind::Removed { id, .. } => {
                if let Some(watch) = self.watches.get_mut(id) {
                    watch.removed = true;
                }
            }
            TerminalEventKind::Created(_) => {}
        }
    }

    pub(super) fn tick(&mut self, app: &App, stopping: bool) {
        if self.watches.is_empty() {
            return;
        }
        self.watches.retain(|_, watch| {
            watch
                .subscribers
                .retain(|subscriber| subscriber.sink.initialized().is_some());
            !watch.subscribers.is_empty()
        });
        let jobs = self
            .watches
            .iter()
            .map(|(&id, watch)| {
                let end = if stopping {
                    Some(FrameEnd::Stopping)
                } else if let Some((at, exit)) = &watch.exit {
                    // Child exit and the PTY's last read can arrive in either order.
                    // Bound the grace period when a descendant still holds the PTY.
                    (app.terminal_frame_reader_finished(id) || at.elapsed() >= EXIT_DRAIN_LIMIT)
                        .then(|| FrameEnd::Exited(exit.clone()))
                } else {
                    watch.removed.then_some(FrameEnd::Removed)
                };
                FrameJob {
                    id,
                    source: watch.source.clone(),
                    subscribers: watch.subscribers.clone(),
                    end,
                }
            })
            .collect();
        *self.mailbox.lock().unwrap() = Some(jobs);
        let _ = self.wake.try_send(());
    }

    #[cfg(test)]
    pub(super) fn produced(&self) -> usize {
        self.produced.load(std::sync::atomic::Ordering::Relaxed)
    }
}

struct CachedFrame {
    revision: u64,
    seq: u64,
    body: Arc<Vec<u8>>,
}

struct FrameProducer {
    instance: InstanceId,
    headless: bool,
    cached: HashMap<ShellId, CachedFrame>,
    #[cfg(test)]
    produced: Arc<std::sync::atomic::AtomicUsize>,
}

impl FrameProducer {
    fn encode(&self, body: &ScreenMessage<'_>) -> Result<Arc<Vec<u8>>, WireError> {
        protocol::serialize_bounded(body, MAX_RESPONSE_FRAME_BYTES).map(Arc::new)
    }

    fn fail(&self, job: &FrameJob, error: WireError) {
        let body = protocol::serialize_response(
            &WireResponse::error(&self.instance, error),
            MAX_RESPONSE_FRAME_BYTES,
        )
        .expect("bounded frame subscription error");
        let body = Arc::new(body);
        for subscriber in &job.subscribers {
            subscriber.sink.publish(None, None, Some(Arc::clone(&body)));
        }
    }

    fn publish(&mut self, job: FrameJob) {
        let mut subscribers = job
            .subscribers
            .iter()
            .filter_map(|subscriber| Some((subscriber, subscriber.sink.initialized()?)))
            .peekable();
        if subscribers.peek().is_none() {
            return;
        }
        if matches!(job.end, Some(FrameEnd::Removed)) {
            self.fail(
                &job,
                WireError::new(
                    WireErrorCode::UnknownTerminal,
                    "terminal was removed before its exit could be observed",
                ),
            );
            return;
        }

        let cached = self.cached.get(&job.id);
        let stopping = matches!(job.end, Some(FrameEnd::Stopping));
        let exiting = matches!(job.end, Some(FrameEnd::Exited(_)));
        let snapshot = if stopping && cached.is_some() {
            Ok(None)
        } else {
            job.source.snapshot(
                cached.filter(|_| !exiting).map(|frame| frame.revision),
                MAX_FRAME_CELLS,
                MAX_RESPONSE_FRAME_BYTES,
            )
        };
        let changed = match snapshot {
            Ok(Some((revision, screen))) => {
                let seq = cached.map_or(2, |frame| frame.seq + 1);
                let encoded = self.encode(&ScreenMessage::Frame {
                    seq,
                    cols: screen.lines.first().map_or(0, Vec::len),
                    rows: screen.lines.len(),
                    cursor: screen.cursor,
                    scrollback: screen.scrollback,
                    history: screen.history,
                    lines: &screen.lines,
                });
                let body = match encoded {
                    Ok(body) => body,
                    Err(error) => {
                        self.fail(&job, error);
                        return;
                    }
                };
                #[cfg(test)]
                self.produced
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.cached.insert(
                    job.id,
                    CachedFrame {
                        revision,
                        seq,
                        body,
                    },
                );
                true
            }
            Ok(None) => false,
            Err(FrameSnapshotError::Busy) if !stopping => return,
            Err(error) => {
                let error = match error {
                    FrameSnapshotError::Busy => WireError::new(
                        WireErrorCode::Busy,
                        "terminal emulator is busy during shutdown",
                    ),
                    FrameSnapshotError::Unavailable => WireError::new(
                        WireErrorCode::EmulatorUnavailable,
                        "terminal emulator state is unavailable",
                    ),
                    FrameSnapshotError::TooLarge => WireError::new(
                        WireErrorCode::TooLarge,
                        "screen frame exceeds the 8 MiB response bound",
                    ),
                };
                self.fail(&job, error);
                return;
            }
        };

        let frame = &self.cached[&job.id];
        let end = match &job.end {
            Some(FrameEnd::Exited(exit)) => Some(ScreenMessage::TerminalExited {
                seq: frame.seq + 1,
                exit_code: exit.effective_code(),
                exit_signal: exit.signal.as_ref().map(TerminalSignal::label),
            }),
            Some(FrameEnd::Stopping) => Some(ScreenMessage::ServerStopping { seq: frame.seq + 1 }),
            _ => None,
        }
        .map(|message| {
            self.encode(&message)
                .expect("bounded frame lifecycle notice")
        });

        for (subscriber, initialized) in subscribers {
            let subscribed = if initialized {
                None
            } else {
                let message = ScreenMessage::Subscribed {
                    seq: frame.seq - 1,
                    terminal: WireEventTerminal::from_domain(
                        &self.instance,
                        &subscriber.summary,
                        self.headless,
                    ),
                };
                match self.encode(&message) {
                    Ok(body) => Some(body),
                    Err(error) => {
                        self.fail(&job, error);
                        return;
                    }
                }
            };
            if subscribed.is_some() || changed || end.is_some() {
                let body = (subscribed.is_some() || (changed && !stopping))
                    .then(|| Arc::clone(&frame.body));
                subscriber.sink.publish(subscribed, body, end.clone());
            }
        }
    }
}

#[cfg(test)]
#[test]
fn screen_frames_producer_shares_payloads_skips_idle_and_preserves_signal_exit() {
    use crate::TerminalStatus;
    use std::sync::atomic::Ordering;

    let instance = InstanceId::generate();
    let mut producer = FrameProducer {
        instance,
        headless: true,
        cached: HashMap::new(),
        produced: Arc::default(),
    };
    let id = ShellId::parse_decimal("1").unwrap();
    let (source, feed) = TerminalFrameSource::for_test(160, 48);
    let (first, read_first) = FrameSink::for_test();
    let (second, read_second) = FrameSink::for_test();
    let summary = TerminalSummary {
        id,
        title: "screen".into(),
        status: TerminalStatus::Running,
        dimensions: Some(crate::TerminalDimensions {
            columns: 160,
            rows: 48,
        }),
        placement: crate::TerminalPlacement::Detached,
        exit: None,
    };
    let job = |end| FrameJob {
        id,
        source: source.clone(),
        subscribers: vec![
            FrameSubscriber {
                summary: summary.clone(),
                sink: first.clone(),
            },
            FrameSubscriber {
                summary: summary.clone(),
                sink: second.clone(),
            },
        ],
        end,
    };
    producer.publish(job(None));
    let decode = |body: &Arc<Vec<u8>>| serde_json::from_slice::<serde_json::Value>(body).unwrap();
    assert_eq!(decode(&read_first().unwrap())["type"], "subscribed");
    assert_eq!(decode(&read_second().unwrap())["type"], "subscribed");
    let initial = read_first().unwrap();
    assert!(Arc::ptr_eq(&initial, &read_second().unwrap()));
    let initial_value = decode(&initial);
    assert_eq!(initial_value["seq"], 2);
    assert_eq!(initial_value["cols"], 160);
    assert_eq!(initial_value["rows"], 48);
    assert_eq!(producer.produced.load(Ordering::Relaxed), 1);
    producer.publish(job(None));
    assert!(read_first().is_none() && read_second().is_none());

    let flood_started = Instant::now();
    for _ in 0..4 {
        for _ in 0..200 {
            feed(b"\r\noutput chunk");
        }
        producer.publish(job(None));
        assert!(read_first().is_some());
    }
    assert_eq!(producer.produced.load(Ordering::Relaxed), 5);
    assert_eq!(decode(&read_second().unwrap())["seq"], 6);
    assert!(read_second().is_none());
    eprintln!(
        "in-process 160x48 screen: {} bytes, {:.1} frames/s over four synthetic flood ticks",
        initial.len(),
        4.0 / flood_started.elapsed().as_secs_f64(),
    );

    feed(b"\x1b[1;1HFINAL");
    producer.publish(job(Some(FrameEnd::Exited(TerminalExit {
        code: 0,
        signal: Some(TerminalSignal {
            name: "SIGKILL".into(),
            number: Some(9),
        }),
        exited_at: String::new(),
    }))));
    let final_frame = read_first().unwrap();
    assert!(Arc::ptr_eq(&final_frame, &read_second().unwrap()));
    assert_eq!(decode(&final_frame)["lines"][0][0]["t"], "F");
    let exited = read_first().unwrap();
    assert!(Arc::ptr_eq(&exited, &read_second().unwrap()));
    assert_eq!(
        decode(&exited),
        serde_json::json!({
            "type": "terminal_exited", "seq": 8, "exit_code": 137, "exit_signal": "SIGKILL (9)"
        })
    );
    assert!(read_first().is_none() && read_second().is_none());
}
