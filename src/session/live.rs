//! Follow one append-only recording. Only the owner knows when EOF is permanent.
use super::{io, File, Ingestor, PathBuf, Read, Session};
use std::{
    sync::{
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex,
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

pub enum Update {
    Snapshot(Session),
    Finished(Session, bool),
    Error(io::Error),
}

type Slot = Arc<Mutex<Option<Update>>>;

pub struct Reader {
    slot: Slot,
    finish: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Reader {
    /// Resolve once, allowing a managed child to create the file after startup.
    pub fn start(
        adapter: &'static str,
        mut resolve: impl FnMut() -> io::Result<Option<PathBuf>> + Send + 'static,
    ) -> io::Result<Self> {
        let slot = Slot::default();
        let out = slot.clone();
        let (finish, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("recording".into())
            .spawn(move || {
                let publish = |update| *out.lock().unwrap() = Some(update);
                let mut run = || -> io::Result<()> {
                    let mut stream = None;
                    let mut exiting = false;
                    let mut delay = Duration::ZERO;
                    let mut published = None;
                    let mut last = Instant::now();
                    loop {
                        match rx.recv_timeout(delay) {
                            Ok(()) => exiting = true,
                            Err(RecvTimeoutError::Disconnected) => return Ok(()),
                            Err(RecvTimeoutError::Timeout) => {}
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
                            publish(Update::Finished(
                                stream.take().unwrap().input.finish(),
                                partial,
                            ));
                            return Ok(());
                        }
                        if published != Some(s.input.line) && (!more || last.elapsed() >= POLL) {
                            publish(Update::Snapshot(s.input.snapshot().clone()));
                            published = Some(s.input.line);
                            last = Instant::now();
                        }
                    }
                };
                if let Err(e) = run() {
                    publish(Update::Error(e))
                }
            })?;
        Ok(Self {
            slot,
            finish: Some(finish),
            worker: Some(worker),
        })
    }
    pub fn finish(&self) {
        if let Some(tx) = &self.finish {
            let _ = tx.send(());
        }
    }
    pub fn take(&self) -> Option<Update> {
        self.slot.try_lock().ok()?.take()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.finish.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    fn fixture(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gevh-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        dir.join("events.jsonl")
    }
    #[test]
    fn growing() {
        let path = fixture("growth");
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
        let path = fixture("failure");
        std::fs::write(&path, b"{}\n").unwrap();
        let start = || {
            let file = path.clone();
            Reader::start("gev", move || Ok(Some(file.clone()))).unwrap()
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
        let r = Reader::start("gev", move || Ok(Some(path.clone()))).unwrap();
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
            let path = fixture("change");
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
}
