//! Follow one append-only recording. Only the owner knows when EOF is permanent.
use super::{io, File, Ingestor, PathBuf, Read, Session};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(150);

#[cfg(unix)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok((m.dev(), m.ino()))
}

#[cfg(windows)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: file owns a valid handle for the call, which initializes info on success.
    let info = unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
            return Err(io::Error::last_os_error());
        }
        info.assume_init()
    };
    Ok((
        info.dwVolumeSerialNumber.into(),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

struct Stream {
    file: File,
    path: PathBuf,
    offset: u64,
    input: Ingestor,
    pending: Vec<u8>,
    retry: Option<Instant>,
}

impl Stream {
    fn open(adapter: &str, path: PathBuf) -> io::Result<Self> {
        let file = File::open(&path)?;
        let input = Ingestor::new(adapter, &path)?;
        Ok(Self {
            file,
            path,
            offset: 0,
            input,
            pending: vec![],
            retry: None,
        })
    }

    // Return true when there is another batch to drain without waiting.
    fn batch(&mut self, exiting: bool) -> io::Result<bool> {
        let current = File::open(&self.path)?;
        if identity(&current)? != identity(&self.file)? {
            return Err(io::Error::other("recording replaced"));
        }
        let len = current.metadata()?.len();
        if len < self.offset {
            return Err(io::Error::other("recording truncated"));
        }
        if self.pending.is_empty() && len > self.offset {
            self.pending
                .resize((len - self.offset).min(65536) as usize, 0);
            let n = self.file.read(&mut self.pending)?;
            if n == 0 {
                return Err(io::Error::other("unexpected recording EOF"));
            }
            self.pending.truncate(n);
            self.offset += n as u64;
        }
        if let Some(since) = self.retry {
            if exiting || since.elapsed() >= Duration::from_secs(3) {
                // Commit only this record with the ordinary missing-evidence semantics.
                self.input.push(b"\n");
                self.pending.remove(0);
                self.retry = None;
            }
        }
        let n = self.input.feed(&self.pending, !exiting);
        self.pending.drain(..n);
        if !self.pending.is_empty() {
            self.retry.get_or_insert_with(Instant::now);
            return Ok(exiting);
        }
        self.retry = None;
        Ok(self.offset < len)
    }
}

/// One immutable snapshot with its prepared projection and worker revision.
///
/// `revision` is monotonic within one live reader lifecycle, so the UI can
/// reject stale or out-of-order prepared results before installation.
pub struct PreparedSnapshot<P> {
    pub snapshot: Session,
    pub prepared: P,
    pub revision: u64,
}

pub enum Update<P = ()> {
    Snapshot(PreparedSnapshot<P>),
    Finished(PreparedSnapshot<P>, bool),
    Error(io::Error),
}

type Slot<P> = Arc<Mutex<Option<Update<P>>>>;

enum RawJob {
    Snapshot {
        snapshot: Session,
        revision: u64,
    },
    Finished {
        snapshot: Session,
        revision: u64,
        partial: bool,
    },
    Error {
        error: io::Error,
    },
}

impl RawJob {
    fn is_terminal(&self) -> bool {
        !matches!(self, Self::Snapshot { .. })
    }
}

struct MailboxState {
    pending: Option<RawJob>,
    closed: bool,
    cancelled: bool,
}

/// One-slot latest-wins handoff from the reader/ingestion worker to the
/// projection preparation worker. Pending work is strictly bounded by one job;
/// a terminal final/error job is never replaced by an ordinary snapshot.
struct Mailbox {
    state: Mutex<MailboxState>,
    cv: Condvar,
}

impl Mailbox {
    fn new() -> Self {
        Self {
            state: Mutex::new(MailboxState {
                pending: None,
                closed: false,
                cancelled: false,
            }),
            cv: Condvar::new(),
        }
    }

    fn send_latest(&self, job: RawJob) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.cancelled
            || state.closed
            || state.pending.as_ref().is_some_and(RawJob::is_terminal)
        {
            return false;
        }
        state.pending = Some(job);
        self.cv.notify_one();
        true
    }

    fn send_terminal(&self, job: RawJob) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.cancelled
            || state.closed
            || state.pending.as_ref().is_some_and(RawJob::is_terminal)
        {
            return false;
        }
        state.pending = Some(job);
        self.cv.notify_one();
        true
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        self.cv.notify_all();
    }

    fn cancel(&self) {
        let mut state = self.state.lock().unwrap();
        state.cancelled = true;
        state.closed = true;
        self.cv.notify_all();
    }

    fn take(&self, cancel: &AtomicBool) -> Option<RawJob> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.cancelled || cancel.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(job) = state.pending.take() {
                return Some(job);
            }
            if state.closed {
                return None;
            }
            state = self.cv.wait(state).unwrap();
        }
    }

    fn discard_pending(&self) {
        let pending = {
            let mut state = self.state.lock().unwrap();
            state.pending.take()
        };
        drop(pending);
    }
}

pub struct Reader<P = ()> {
    slot: Slot<P>,
    mailbox: Arc<Mailbox>,
    cancel: Arc<AtomicBool>,
    finish: Option<mpsc::Sender<()>>,
    ingestion: Option<thread::JoinHandle<()>>,
    projection: Option<thread::JoinHandle<()>>,
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "recording preparation panicked".into()
    }
}

impl<P: Send + 'static> Reader<P> {
    /// Resolve once, allowing a managed child to create the file after startup.
    ///
    /// The existing `"recording"` worker keeps reading/ingesting and handoff
    /// cadence; a separate bounded `"recording-projections"` worker runs
    /// `prepare` over one latest-wins pending snapshot at a time. Snapshot and
    /// prepared value are transferred and installed together without another
    /// clone. Preparation panics publish an observable `Update::Error`.
    pub fn start(
        adapter: &'static str,
        mut resolve: impl FnMut() -> io::Result<Option<PathBuf>> + Send + 'static,
        prepare: impl Fn(&Session) -> P + Send + 'static,
    ) -> io::Result<Self> {
        let slot = Slot::<P>::default();
        let mailbox = Arc::new(Mailbox::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let (finish, rx) = mpsc::channel();

        let out = slot.clone();
        let worker_mail = mailbox.clone();
        let worker_cancel = cancel.clone();
        let projection = thread::Builder::new()
            .name("recording-projections".into())
            .spawn(move || {
                let publish = |update: Update<P>| *out.lock().unwrap() = Some(update);
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    while let Some(job) = worker_mail.take(&worker_cancel) {
                        match job {
                            RawJob::Snapshot { snapshot, revision } => {
                                let prepared = prepare(&snapshot);
                                if worker_cancel.load(Ordering::SeqCst) {
                                    return;
                                }
                                publish(Update::Snapshot(PreparedSnapshot {
                                    snapshot,
                                    prepared,
                                    revision,
                                }));
                            }
                            RawJob::Finished {
                                snapshot,
                                revision,
                                partial,
                            } => {
                                let prepared = prepare(&snapshot);
                                if worker_cancel.load(Ordering::SeqCst) {
                                    return;
                                }
                                publish(Update::Finished(
                                    PreparedSnapshot {
                                        snapshot,
                                        prepared,
                                        revision,
                                    },
                                    partial,
                                ));
                                return;
                            }
                            RawJob::Error { error } => {
                                if !worker_cancel.load(Ordering::SeqCst) {
                                    publish(Update::Error(error));
                                }
                                worker_cancel.store(true, Ordering::SeqCst);
                                return;
                            }
                        }
                    }
                }));
                if let Err(payload) = outcome {
                    if !worker_cancel.load(Ordering::SeqCst) {
                        publish(Update::Error(io::Error::other(format!(
                            "recording projection worker panicked: {}",
                            panic_message(payload)
                        ))));
                    }
                    worker_cancel.store(true, Ordering::SeqCst);
                }
                worker_mail.discard_pending();
                worker_mail.close();
            })?;

        let worker_mail = mailbox.clone();
        let worker_cancel = cancel.clone();
        let ingestion = thread::Builder::new()
            .name("recording".into())
            .spawn(move || {
                let outcome =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> io::Result<()> {
                        let mut stream = None;
                        let mut exiting = false;
                        let mut delay = Duration::ZERO;
                        let mut published = None;
                        let mut last = Instant::now();
                        let mut revision = 0u64;
                        loop {
                            if worker_cancel.load(Ordering::SeqCst) {
                                return Ok(());
                            }
                            match rx.recv_timeout(delay) {
                                Ok(()) => exiting = true,
                                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                                Err(RecvTimeoutError::Timeout) => {}
                            }
                            if worker_cancel.load(Ordering::SeqCst) {
                                return Ok(());
                            }
                            delay = POLL;
                            if stream.is_none() {
                                if let Some(path) = resolve()? {
                                    stream = Some(Stream::open(adapter, path)?);
                                } else if exiting {
                                    return Err(io::Error::other("exited without recording"));
                                } else {
                                    continue;
                                }
                            }
                            let s = stream.as_mut().unwrap();
                            let more = s.batch(exiting)?;
                            if more {
                                delay = Duration::ZERO
                            }
                            if exiting && !more {
                                let partial = !s.input.tail.is_empty();
                                let snapshot = stream.take().unwrap().input.finish();
                                revision = revision.wrapping_add(1);
                                worker_mail.send_terminal(RawJob::Finished {
                                    snapshot,
                                    revision,
                                    partial,
                                });
                                return Ok(());
                            }
                            if published != Some(s.input.line) && (!more || last.elapsed() >= POLL)
                            {
                                let snapshot = s.input.snapshot().clone();
                                revision = revision.wrapping_add(1);
                                if !worker_mail.send_latest(RawJob::Snapshot { snapshot, revision })
                                {
                                    return Ok(());
                                }
                                published = Some(s.input.line);
                                last = Instant::now();
                            }
                        }
                    }));
                match outcome {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        worker_mail.send_terminal(RawJob::Error { error });
                    }
                    Err(payload) => {
                        worker_mail.send_terminal(RawJob::Error {
                            error: io::Error::other(format!(
                                "recording worker panicked: {}",
                                panic_message(payload)
                            )),
                        });
                    }
                }
                worker_mail.close();
            })?;

        Ok(Self {
            slot,
            mailbox,
            cancel,
            finish: Some(finish),
            ingestion: Some(ingestion),
            projection: Some(projection),
        })
    }
}

impl<P> Reader<P> {
    pub fn finish(&self) {
        if let Some(tx) = &self.finish {
            let _ = tx.send(());
        }
    }
    pub fn take(&self) -> Option<Update<P>> {
        self.slot.try_lock().ok()?.take()
    }
}

impl<P> Drop for Reader<P> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.mailbox.cancel();
        self.finish.take();
        if let Some(worker) = self.ingestion.take() {
            let _ = worker.join();
        }
        if let Some(worker) = self.projection.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    fn fixture(name: &str) -> (crate::temp::TestDir, PathBuf) {
        let dir = crate::temp::TestDir::new(name);
        let path = dir.join("events.jsonl");
        (dir, path)
    }
    #[test]
    fn growing() {
        let (_fixture, path) = fixture("growth");
        let base = std::path::Path::new("tests/fixtures/gev/direct");
        let text = fs::read_to_string(base.join("events.jsonl"))
            .unwrap()
            .replace("sample", "漢");
        let split = text.find('漢').unwrap() + 1;
        let mut file = File::create(&path).unwrap();
        file.write_all(&text.as_bytes()[..split]).unwrap();
        let mut s = Stream::open("gev", path.clone()).unwrap();
        for _ in 0..3 {
            assert!(!s.batch(false).unwrap());
            assert_eq!(s.input.line, 1);
        }
        file.write_all(&text.as_bytes()[split..]).unwrap();
        s.batch(false).unwrap();
        assert_eq!(s.input.line, 2);
        let dir = path.parent().unwrap().join("payloads");
        fs::create_dir(&dir).unwrap();
        for name in ["t1-r1-request.json", "t1-r1-response.json"] {
            fs::copy(base.join("payloads").join(name), dir.join(name)).unwrap();
            s.batch(false).unwrap();
            assert_eq!(s.input.snapshot().activities.len(), 1);
        }
        let result = s.input.finish();
        let expected = super::super::import("gev", &path).unwrap();
        assert_eq!(result.content, expected.content);
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
    #[test]
    fn cancel_and_read_failure() {
        let (_fixture, path) = fixture("failure");
        std::fs::write(&path, b"{}\n").unwrap();
        let start = || {
            let file = path.clone();
            Reader::start("gev", move || Ok(Some(file.clone())), |_| ()).unwrap()
        };
        let wait = |r: &Reader| {
            for _ in 0..200 {
                if let Some(update) = r.take() {
                    return update;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("reader timed out")
        };
        let r = start();
        assert!(matches!(wait(&r), Update::Snapshot(_)));
        drop(r);
        let r = start();
        assert!(matches!(wait(&r), Update::Snapshot(_)));
        fs::rename(&path, path.with_extension("old")).unwrap();
        assert!(matches!(wait(&r), Update::Error(_)));
    }

    #[test]
    #[ignore = "manual idle resource measurement"]
    fn idle_probe() {
        let path = std::path::PathBuf::from("tests/fixtures/gev/direct/events.jsonl");
        thread::sleep(Duration::from_secs(2));
        let r = Reader::start("gev", move || Ok(Some(path.clone())), |_| ()).unwrap();
        thread::sleep(Duration::from_secs(10));
        assert!(matches!(r.take(), Some(Update::Snapshot(_))));
        let start = Instant::now();
        drop(r);
        eprintln!("reader shutdown {:?}", start.elapsed());
        thread::sleep(Duration::from_secs(2));
    }

    #[test]
    fn changed_file() {
        for replace in [true, false] {
            let (_fixture, path) = fixture("change");
            fs::write(&path, b"{}\n").unwrap();
            let mut s = Stream::open("gev", path.clone()).unwrap();
            s.batch(false).unwrap();
            if replace {
                fs::rename(&path, path.with_extension("old")).unwrap();
                fs::write(&path, b"{}\n").unwrap();
            } else {
                fs::write(&path, b"").unwrap();
            }
            assert!(s.batch(false).is_err());
        }
    }

    #[test]
    fn prepared_snapshot_is_built_once_before_publication_and_latest_wins() {
        let (_fixture, path) = fixture("prepared-latest-wins");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        let lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
        let initial = lines[..2].concat();
        fs::write(&path, initial).unwrap();
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_path = path.clone();
        let worker_started = started.clone();
        let worker_release = release.clone();
        let worker_calls = calls.clone();
        let reader = Reader::<usize>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |session| {
                let n = worker_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    worker_started.store(true, std::sync::atomic::Ordering::SeqCst);
                    while !worker_release.load(std::sync::atomic::Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                session.raw_records.len()
            },
        )
        .unwrap();
        let wait_start = Instant::now();
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        // Append many records while the first preparation is still running.
        // The one-slot publication must not accumulate one pending update per
        // record; the next prepared revision carries the complete evidence.
        {
            let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
            for line in &lines[2..] {
                file.write_all(line.as_bytes()).unwrap();
            }
            file.flush().unwrap();
        }
        assert!(
            reader.slot.lock().unwrap().is_none(),
            "nothing is published while the first preparation is in flight"
        );
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        let expect = super::super::import("codex", &path)
            .unwrap()
            .raw_records
            .len();
        let wait_start = Instant::now();
        loop {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            let built = calls.load(std::sync::atomic::Ordering::SeqCst);
            let has_latest = reader.slot.lock().unwrap().as_ref().is_some_and(|update| {
                matches!(
                    update,
                    Update::Snapshot(prepared)
                        if prepared.revision == 2
                            && prepared.snapshot.raw_records.len() == expect
                )
            });
            if built >= 2 && has_latest {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let update = reader.take().expect("latest prepared revision pending");
        match update {
            Update::Snapshot(prepared) => {
                assert_eq!(prepared.revision, 2);
                assert_eq!(prepared.prepared, expect);
                assert_eq!(prepared.snapshot.raw_records.len(), expect);
            }
            _ => panic!("expected snapshot update"),
        }
        assert!(
            reader.take().is_none(),
            "only one pending update is retained"
        );
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) <= 3,
            "many appended records must coalesce into bounded preparation work"
        );
        assert!(reader.slot.lock().unwrap().is_none());
    }

    #[test]
    fn finish_during_preparation_delivers_final_prepared_revision() {
        let (_fixture, path) = fixture("prepared-finish");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        let lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
        fs::write(&path, lines[..2].concat()).unwrap();
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_path = path.clone();
        let worker_started = started.clone();
        let worker_release = release.clone();
        let worker_calls = calls.clone();
        let reader = Reader::<usize>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |session| {
                let n = worker_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    worker_started.store(true, std::sync::atomic::Ordering::SeqCst);
                    while !worker_release.load(std::sync::atomic::Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                session.raw_records.len()
            },
        )
        .unwrap();
        let wait_start = Instant::now();
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        {
            let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
            for line in &lines[2..] {
                file.write_all(line.as_bytes()).unwrap();
            }
            file.flush().unwrap();
        }
        reader.finish();
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        let expected = super::super::import("codex", &path)
            .unwrap()
            .raw_records
            .len();
        let mut last_revision = 0u64;
        let mut saw_final = false;
        let wait_start = Instant::now();
        while !saw_final {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            let Some(update) = reader.take() else {
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            match update {
                Update::Snapshot(prepared) => {
                    assert!(prepared.revision > last_revision);
                    last_revision = prepared.revision;
                }
                Update::Finished(prepared, partial) => {
                    assert!(!partial);
                    assert!(prepared.revision > last_revision);
                    assert_eq!(prepared.snapshot.raw_records.len(), expected);
                    assert_eq!(prepared.prepared, expected);
                    saw_final = true;
                }
                Update::Error(error) => panic!("unexpected error: {error}"),
            }
        }
        thread::sleep(Duration::from_millis(20));
        assert!(reader.take().is_none(), "finalization is terminal");
    }

    #[test]
    fn panicking_preparation_publishes_error_and_does_not_hang() {
        let (_fixture, path) = fixture("prepared-panic");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        fs::write(&path, text).unwrap();
        let reader_path = path.clone();
        let reader = Reader::<()>::start(
            "codex",
            move || Ok(Some(reader_path.clone())),
            |_| panic!("projection preparation failed"),
        )
        .unwrap();
        let wait_start = Instant::now();
        let error = loop {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            match reader.take() {
                Some(Update::Error(error)) => break error.to_string(),
                Some(_) => continue,
                None => thread::sleep(Duration::from_millis(1)),
            }
        };
        assert!(
            error.contains("panicked") && error.contains("projection preparation failed"),
            "unexpected error: {error}"
        );
        drop(reader);
    }

    #[test]
    fn drop_during_preparation_cancels_within_bounded_time() {
        let (_fixture, path) = fixture("prepared-drop");
        let text = fs::read_to_string("tests/fixtures/greeting-codex.jsonl").unwrap();
        fs::write(&path, text).unwrap();
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_path = path.clone();
        let worker_started = started.clone();
        let reader = Reader::<()>::start(
            "codex",
            move || Ok(Some(worker_path.clone())),
            move |_| {
                worker_started.store(true, std::sync::atomic::Ordering::SeqCst);
                thread::sleep(Duration::from_millis(80));
            },
        )
        .unwrap();
        let wait_start = Instant::now();
        while !started.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        let drop_start = Instant::now();
        drop(reader);
        assert!(
            drop_start.elapsed() < Duration::from_secs(1),
            "drop waited too long: {:?}",
            drop_start.elapsed()
        );
    }
}
