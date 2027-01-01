//! Process-wide wake for event loops that also wait on worker-thread activity.
//!
//! The headless server owns all terminal and viewer state on one app thread,
//! but terminal readers and workspace input readers produce facts on worker
//! threads. They bump a pending flag and notify this condvar so the event loop
//! can wake for that work instead of sleeping until its next poll deadline.

use std::sync::{Condvar, LazyLock, Mutex};
use std::time::Duration;

struct ActivityWake {
    pending: Mutex<bool>,
    changed: Condvar,
}

impl ActivityWake {
    fn new() -> Self {
        Self {
            pending: Mutex::new(false),
            changed: Condvar::new(),
        }
    }

    fn notify(&self) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *pending = true;
        self.changed.notify_all();
    }

    fn wait_timeout(&self, timeout: Duration) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *pending {
            *pending = false;
            return;
        }
        let (mut pending, _) = self
            .changed
            .wait_timeout_while(pending, timeout, |pending| !*pending)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *pending {
            *pending = false;
        }
    }
}

static WAKE: LazyLock<ActivityWake> = LazyLock::new(ActivityWake::new);

pub(crate) fn notify() {
    WAKE.notify();
}

pub(crate) fn wait_timeout(timeout: Duration) {
    WAKE.wait_timeout(timeout);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn pending_notification_wakes_without_waiting_and_is_consumed() {
        let wake = ActivityWake::new();
        wake.notify();
        let start = Instant::now();
        wake.wait_timeout(Duration::from_secs(1));
        assert!(start.elapsed() < Duration::from_millis(200));
        let start = Instant::now();
        wake.wait_timeout(Duration::from_millis(10));
        assert!(start.elapsed() >= Duration::from_millis(5));
    }

    #[test]
    fn notification_from_worker_thread_wakes_waiter_before_timeout() {
        let wake = Arc::new(ActivityWake::new());
        let worker_wake = Arc::clone(&wake);
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            worker_wake.notify();
        });
        let start = Instant::now();
        wake.wait_timeout(Duration::from_secs(2));
        let elapsed = start.elapsed();
        worker.join().unwrap();
        assert!(elapsed >= Duration::from_millis(5), "{elapsed:?}");
        assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    }
}
