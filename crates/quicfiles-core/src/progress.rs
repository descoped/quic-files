//! Counts bytes as they go out, for progress and speed.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub struct Progress {
    len: u64,
    /// The furthest byte of the file sent so far.
    furthest: AtomicU64,
    /// All bytes sent, for the speed.
    sent: AtomicU64,
    active: AtomicU32,
    /// The speed of the latest download, in bytes a second, as last measured while it ran.
    speed: AtomicU64,
}

impl Progress {
    pub fn new(len: u64) -> Progress {
        Progress {
            len,
            furthest: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            active: AtomicU32::new(0),
            speed: AtomicU64::new(0),
        }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn begin(&self) {
        self.active.fetch_add(1, Ordering::SeqCst);
    }

    pub fn end(&self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn active(&self) -> u32 {
        self.active.load(Ordering::SeqCst)
    }

    pub fn sent(&self, offset_after: u64, bytes: u64) {
        self.furthest.fetch_max(offset_after, Ordering::Relaxed);
        self.sent.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn furthest(&self) -> u64 {
        self.furthest.load(Ordering::Relaxed)
    }

    pub fn total_sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    pub fn set_speed(&self, bytes_per_sec: u64) {
        self.speed.store(bytes_per_sec, Ordering::Relaxed);
    }

    pub fn speed(&self) -> u64 {
        self.speed.load(Ordering::Relaxed)
    }

    pub fn percent(&self, offset: u64) -> u64 {
        percent(offset, self.len)
    }
}

pub fn percent(offset: u64, len: u64) -> u64 {
    (offset * 100).checked_div(len).unwrap_or(100)
}
