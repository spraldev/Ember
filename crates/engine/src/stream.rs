//! bounded progress channel
//! a slow reader loses updates in between but never the last word

use crate::api::RunEvent;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // data behind these locks is replaced whole or appended to
    // so it stays usable even if a holder panicked
    // the panic itself is reported as a failed run
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Buf {
    q: VecDeque<RunEvent>,
    dropped: u32,
    closed: bool,
}
pub(crate) struct Channel {
    buf: Mutex<Buf>,
    ready: Condvar,
    capacity: usize,
}

pub struct ProgressStream(Arc<Channel>);

impl Channel {
    pub fn open(capacity: usize) -> (Weak<Self>, ProgressStream) {
        let c = Arc::new(Self { buf: Mutex::default(), ready: Condvar::new(), capacity: capacity.max(2) });
        (Arc::downgrade(&c), ProgressStream(c))
    }
    /// never blocks because a full buffer discards its oldest entry
    pub fn send(&self, e: RunEvent) {
        let mut b = lock(&self.buf);
        if b.closed {
            return;
        }
        if b.q.len() >= self.capacity {
            b.q.pop_front();
            b.dropped += 1;
        }
        b.closed = e.is_terminal();
        b.q.push_back(e);
        drop(b);
        self.ready.notify_all();
    }
}

impl ProgressStream {
    pub fn recv_timeout(&self, wait: Duration) -> Option<RunEvent> {
        let end = Instant::now() + wait;
        let mut b = lock(&self.0.buf);
        loop {
            if let Some(mut e) = b.q.pop_front() {
                if let RunEvent::Progress { progress } = &mut e {
                    progress.dropped_updates = b.dropped;
                }
                return Some(e);
            }
            let left = end.saturating_duration_since(Instant::now());
            if b.closed || left.is_zero() {
                return None;
            }
            b = self.0.ready.wait_timeout(b, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
    pub fn try_recv(&self) -> Option<RunEvent> {
        self.recv_timeout(Duration::ZERO)
    }
    pub fn is_done(&self) -> bool {
        let b = lock(&self.0.buf);
        b.closed && b.q.is_empty()
    }
    pub fn buffered(&self) -> usize {
        lock(&self.0.buf).q.len()
    }
}

impl Iterator for ProgressStream {
    type Item = RunEvent;
    /// blocks until the next update and ends after the terminal event
    fn next(&mut self) -> Option<RunEvent> {
        loop {
            if let Some(e) = self.recv_timeout(Duration::from_secs(3600)) {
                return Some(e);
            }
            if self.is_done() {
                return None;
            }
        }
    }
}
