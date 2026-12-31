//! Timed delivery of a fixed capture. Only Ingestor interprets the records.
use super::{gev, IngestionPolicy, Ingestor, Session, Value};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub(super) type Sidecars = Arc<BTreeMap<usize, Vec<u8>>>;
const FALLBACK: Duration = Duration::from_millis(250);
const NORMAL: usize = 2;
const SPEEDS: [f64; 8] = [0.25, 0.5, 1., 2., 4., 8., 16., 32.];
const READ_CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadProgress {
    Reading { bytes: u64, total: u64 },
    Interpreting { bytes: u64, total: u64 },
}

#[derive(Debug)]
pub(crate) enum LoadError {
    Cancelled,
    Io(io::Error),
}

impl From<io::Error> for LoadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackAction {
    Slower,
    Toggle,
    Faster,
    Reset,
}

struct Record {
    end: usize,
    at: Duration,
    observed: bool,
    adjusted: bool,
}

pub(crate) struct Playback {
    path: PathBuf,
    adapter: String,
    bytes: Vec<u8>,
    sidecars: Sidecars,
    records: Vec<Record>,
    reader: Option<Ingestor>,
    cursor: usize,
    revealed_through: usize,
    speed: usize,
    last: Option<Instant>,
    elapsed: Duration,
}

fn timestamp(row: &Value) -> Option<OffsetDateTime> {
    let stamp = if row["timestamp"].is_null() {
        &row["ts"]
    } else {
        &row["timestamp"]
    };
    if let Some(raw) = stamp.as_str() {
        if let Ok(observed) = OffsetDateTime::parse(raw, &Rfc3339) {
            return Some(observed);
        }
    }
    // Match the inspector's epoch-millisecond convention.
    let ms = stamp
        .as_i64()
        .or_else(|| stamp.as_str()?.parse::<i64>().ok())?;
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
}

impl Playback {
    pub fn load(adapter: &str, path: &Path) -> io::Result<(Self, Session)> {
        let cancel = AtomicBool::new(false);
        match Self::load_controlled(adapter, path, &cancel, &mut |_| {}) {
            Ok(loaded) => Ok(loaded),
            Err(LoadError::Cancelled) => unreachable!("synchronous load is never cancelled"),
            Err(LoadError::Io(error)) => Err(error),
        }
    }

    /// Background/controlled loading. The recording is captured at the byte
    /// length observed when it is opened: later appends are outside this load,
    /// while a truncation before that boundary fails with an actionable error.
    pub(crate) fn load_controlled(
        adapter: &str,
        path: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(LoadProgress),
    ) -> Result<(Self, Session), LoadError> {
        let reader = Ingestor::new(adapter, path)?;
        let mut file = File::open(&reader.path)?;
        let total = file.metadata()?.len();
        progress(LoadProgress::Reading { bytes: 0, total });
        let capacity = usize::try_from(total).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "recording is too large to capture on this platform",
            )
        })?;
        let mut bytes = Vec::with_capacity(capacity);
        let mut chunk = [0u8; READ_CHUNK];
        while (bytes.len() as u64) < total {
            if cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
            let want = usize::try_from((total - bytes.len() as u64).min(READ_CHUNK as u64))
                .expect("chunk fits usize");
            match file.read(&mut chunk[..want]) {
                Ok(0) => {
                    return Err(LoadError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!(
                            "recording truncated during loading: captured {} bytes, read {}",
                            total,
                            bytes.len()
                        ),
                    )));
                }
                Ok(n) => {
                    bytes.extend_from_slice(&chunk[..n]);
                    progress(LoadProgress::Reading {
                        bytes: bytes.len() as u64,
                        total,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(LoadError::Io(error)),
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(LoadError::Cancelled);
        }
        Self::prepare_inner(adapter, reader, bytes, Some((cancel, total, progress)))
    }

    #[cfg(test)]
    fn prepare(adapter: &str, reader: Ingestor, bytes: Vec<u8>) -> (Self, Session) {
        Self::prepare_inner(adapter, reader, bytes, None)
            .expect("uncontrolled playback preparation cannot be cancelled")
    }

    fn prepare_inner(
        adapter: &str,
        mut reader: Ingestor,
        bytes: Vec<u8>,
        mut control: Option<(&AtomicBool, u64, &mut dyn FnMut(LoadProgress))>,
    ) -> Result<(Self, Session), LoadError> {
        reader.set_policy(IngestionPolicy::CompleteRecording);
        let mut records = Vec::new();
        let mut sidecars = BTreeMap::new();
        let mut previous = None;
        let mut at = Duration::ZERO;
        let mut adjusted = false;
        let mut end = 0;
        for (line_index, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
            if line_index % 128 == 0 {
                if let Some((cancel, _, _)) = &control {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(LoadError::Cancelled);
                    }
                }
            }
            let row = serde_json::from_slice(line).unwrap_or(Value::Null);
            let stamp = timestamp(&row);
            let observed = stamp.is_some_and(|time| previous.is_none_or(|prev| time >= prev));
            if !records.is_empty() {
                let gap = stamp
                    .zip(previous)
                    .and_then(|(b, a): (_, OffsetDateTime)| Duration::try_from(b - a).ok());
                adjusted |= gap.is_none();
                at = at.saturating_add(gap.unwrap_or(FALLBACK));
            }
            previous = stamp;
            if adapter == "gev" {
                if let Some(payload) = gev::sidecar(&reader.path, &row) {
                    sidecars.insert(records.len() + 1, payload);
                }
            }
            end += line.len();
            records.push(Record {
                end,
                at,
                observed,
                adjusted,
            });
        }
        let sidecars = Arc::new(sidecars);
        reader.sidecars = Some(sidecars.clone());
        if let Some((cancel, total, progress)) = control.as_mut() {
            let cancel = *cancel;
            let total = *total;
            let mut offset = 0usize;
            while offset < bytes.len() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(LoadError::Cancelled);
                }
                let end = (offset + READ_CHUNK).min(bytes.len());
                reader.push(&bytes[offset..end]);
                offset = end;
                (*progress)(LoadProgress::Interpreting {
                    bytes: offset as u64,
                    total,
                });
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
        } else {
            reader.push(&bytes);
        }
        let cursor = records.len();
        let playback = Self {
            path: reader.path.clone(),
            adapter: adapter.into(),
            bytes,
            sidecars,
            records,
            reader: None,
            cursor,
            revealed_through: cursor,
            speed: NORMAL,
            last: None,
            elapsed: at,
        };
        if let Some((cancel, _, _)) = &control {
            if cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
        }
        let session = reader.finish();
        if let Some((cancel, _, _)) = &control {
            if cancel.load(Ordering::Relaxed) {
                return Err(LoadError::Cancelled);
            }
        }
        Ok((playback, session))
    }

    /// The recording file this playback was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn open(&self) -> Option<&Session> {
        self.reader.as_ref().map(Ingestor::snapshot)
    }

    /// Scheduled offset and whether normalization used any fallback gaps.
    /// A delivery deadline alone cannot establish an observation timestamp.
    pub fn position(&self, line: usize) -> Option<(Duration, bool)> {
        if self.reader.is_some() && line > self.cursor {
            return None;
        }
        let r = self.records.get(line.checked_sub(1)?)?;
        r.observed.then_some((r.at, r.adjusted))
    }

    pub fn total(&self) -> Option<(Duration, bool)> {
        self.records.last().map(|r| (r.at, r.adjusted))
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    // A fallback affects the clock from the start of that gap onward.
    pub fn approximate(&self, at: Duration) -> bool {
        let next = self.records.partition_point(|r| r.at < at);
        self.records.get(next).is_some_and(|r| r.adjusted)
    }

    pub fn restarting(&self, action: PlaybackAction) -> bool {
        action == PlaybackAction::Toggle && self.reader.is_none()
    }

    pub fn speed(&self) -> f64 {
        SPEEDS[self.speed]
    }

    pub fn playing(&self) -> bool {
        self.last.is_some()
    }

    pub fn control(
        &mut self,
        action: PlaybackAction,
        now: Instant,
        finalized: &mut Option<Session>,
    ) {
        use PlaybackAction::*;
        if self.restarting(action) {
            self.rewind(finalized);
        }
        match action {
            Toggle => self.last = (!self.playing()).then_some(now),
            Faster => self.speed = (self.speed + 1).min(SPEEDS.len() - 1),
            Slower => self.speed = self.speed.saturating_sub(1),
            Reset => self.speed = NORMAL,
        }
    }

    /// Pause playback in place, preserving the current elapsed position.
    pub fn pause(&mut self) {
        self.last = None;
    }

    fn rewind(&mut self, finalized: &mut Option<Session>) {
        // Playback prefixes expose intermediate snapshots, so reconstruction
        // always uses the incremental default policy.
        let mut reader = Ingestor::at_path(&self.adapter, self.path.clone()).unwrap();
        reader.sidecars = Some(self.sidecars.clone());
        self.reader = Some(reader);
        *finalized = None;
        self.cursor = 0;
        self.revealed_through = 0;
        self.elapsed = Duration::ZERO;
    }

    /// Commit the complete due prefix, including ties. An open reader can
    /// continue from its byte offset unless the destination precedes it.
    pub fn seek(&mut self, target: Duration, finalized: &mut Option<Session>) {
        let at = target.min(self.total().unwrap().0);
        let due = self.records.partition_point(|r| r.at <= at);
        if due < self.cursor {
            self.rewind(finalized);
        }
        self.elapsed = at;
        self.deliver(due, finalized);
        self.revealed_through = due;
        // Discard wall time spent previewing and rebuilding the prefix.
        if self.playing() {
            self.last = Some(Instant::now());
        }
    }

    /// Records delivered so far; the last delivered record's 1-based line
    /// is the reveal frontier (0 before playback starts).
    pub fn delivered_records(&self) -> usize {
        self.cursor
    }

    pub fn age(&self, line: usize) -> Option<Duration> {
        if line <= self.revealed_through {
            return None;
        }
        self.reader.as_ref()?;
        let record = self.records.get(line.checked_sub(1)?)?;
        self.elapsed.checked_sub(record.at)
    }

    /// Scheduled record offset in the complete capture, regardless of how much
    /// of the prefix has been delivered so far.
    pub(crate) fn record_time(&self, line: usize) -> Option<Duration> {
        self.records.get(line.checked_sub(1)?).map(|record| record.at)
    }

    /// Whether a record is already complete because playback was seeked past it
    /// or the full capture is finalized (not an active prefix).
    pub(crate) fn revealed(&self, line: usize) -> bool {
        line <= self.revealed_through || self.reader.is_none()
    }

    /// Scheduled gap between `line` and the record immediately before it in
    /// the capture. Used to pace records timestamped only at completion.
    pub fn record_gap(&self, line: usize) -> Option<Duration> {
        let index = line.checked_sub(1)?;
        let current = self.records.get(index)?;
        let previous = index
            .checked_sub(1)
            .and_then(|previous| self.records.get(previous));
        Some(
            previous
                .map_or(Duration::ZERO, |previous| current.at.saturating_sub(previous.at)),
        )
    }

    pub fn frame_deadline(&self) -> Option<Instant> {
        self.last.map(|at| at + Duration::from_millis(33))
    }

    pub fn wakeup(&self, now: Instant) -> Option<Duration> {
        let last = self.last?;
        let remaining = self.records[self.cursor].at.saturating_sub(self.elapsed);
        Some(
            remaining
                .div_f64(self.speed())
                .saturating_sub(now.saturating_duration_since(last)),
        )
    }

    pub fn advance(&mut self, now: Instant, finalized: &mut Option<Session>) -> bool {
        let Some(last) = self.last else { return false };
        self.elapsed = self
            .elapsed
            .saturating_add(now.saturating_duration_since(last).mul_f64(self.speed()))
            .min(self.total().unwrap().0);
        self.last = Some(now);
        // Bound work even for long equal-time runs. A zero wakeup polls for
        // input between batches without moving later observation deadlines.
        let start = self.offset();
        let mut due = self.cursor;
        for record in self.records[self.cursor..].iter().take(64) {
            if record.at > self.elapsed {
                break;
            }
            due += 1;
            if record.end - start >= 256 * 1024 {
                break;
            }
        }
        self.deliver(due, finalized)
    }

    fn offset(&self) -> usize {
        self.cursor
            .checked_sub(1)
            .map_or(0, |i| self.records[i].end)
    }

    fn deliver(&mut self, due: usize, finalized: &mut Option<Session>) -> bool {
        if due == self.cursor {
            return false;
        }
        let start = self.offset();
        self.cursor = due;
        let end = self.offset();
        self.reader.as_mut().unwrap().push(&self.bytes[start..end]);
        if self.cursor == self.records.len() {
            *finalized = Some(self.reader.take().unwrap().finish());
            self.last = None;
        }
        true
    }
}

#[cfg(test)]
mod tests;
