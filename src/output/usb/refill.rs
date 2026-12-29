//! Native reader diagnostics. Only the playback worker formats or saves samples.
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Instant, SystemTime};

#[derive(Debug)]
pub(crate) struct ReaderTiming {
    origin: Instant,
    reading_since: AtomicU64,
    peak_file: AtomicU64,
    peak_read: AtomicU64,
    heartbeat: AtomicU64,
    peak_outside_read: AtomicU64,
    last_commit: AtomicU64,
}

impl Default for ReaderTiming {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            reading_since: AtomicU64::new(0),
            peak_file: AtomicU64::new(0),
            peak_read: AtomicU64::new(0),
            heartbeat: AtomicU64::new(0),
            peak_outside_read: AtomicU64::new(0),
            last_commit: AtomicU64::new(0),
        }
    }
}

impl ReaderTiming {
    // Zero denotes an event that hasn't happened.
    fn now(&self) -> u64 {
        self.origin.elapsed().as_micros() as u64 + 1
    }

    fn beat(&self, now: u64) {
        let last = self.heartbeat.load(Relaxed);
        if last != 0 {
            self.peak_outside_read
                .fetch_max(now.saturating_sub(last), Relaxed);
        }
        self.heartbeat.store(now, Relaxed);
    }

    pub(super) fn begin_read(&self) {
        let now = self.now();
        self.beat(now);
        self.reading_since.store(now, Relaxed);
        crate::reader::timing::begin();
    }

    pub(super) fn end_read(&self) {
        let now = self.now();
        let file_us = crate::reader::timing::finish();
        if file_us > 0 {
            self.peak_file.fetch_max(file_us, Relaxed);
        }
        self.peak_read.fetch_max(
            now.saturating_sub(self.reading_since.load(Relaxed)),
            Relaxed,
        );
        self.heartbeat.store(now, Relaxed);
        self.reading_since.store(0, Relaxed);
    }

    pub(super) fn queue_step(&self, committed: bool) {
        let now = self.now();
        self.beat(now);
        if committed {
            self.last_commit.store(now, Relaxed);
        }
    }

    // Only the control thread drains these interval maxima. The heartbeat
    // continues while the producer sleeps in short increments on a full ring.
    pub(super) fn sample(&self, ring: u64, resume: Option<Resume>) -> Sample {
        let now = self.now();
        let age = |v: &AtomicU64| match v.load(Relaxed) {
            0 => 0,
            t => now.saturating_sub(t),
        };
        let reading_us = age(&self.reading_since);
        Sample {
            ring,
            resume,
            reading_us,
            since_commit_us: age(&self.last_commit),
            peak_file_us: self.peak_file.swap(0, Relaxed),
            peak_read_us: self.peak_read.swap(0, Relaxed).max(reading_us),
            peak_outside_us: self
                .peak_outside_read
                .swap(0, Relaxed)
                .max(if reading_us == 0 {
                    age(&self.heartbeat)
                } else {
                    0
                }),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Resume {
    pub when: SystemTime,
    pub paused_ms: u64,
    pub before: u64,
    pub after: Option<(u64, u64)>,
    at: Instant,
}

#[derive(Default)]
pub(super) struct Pauses {
    paused: Cell<Option<Instant>>,
    resume: Cell<Option<Resume>>,
}

impl Pauses {
    pub(super) fn change(&self, paused: bool, ring: u64) {
        let now = Instant::now();
        if paused {
            self.paused.set(Some(now));
            self.resume.set(None);
        } else if let Some(start) = self.paused.take() {
            self.resume.set(Some(Resume {
                when: SystemTime::now(),
                paused_ms: now.duration_since(start).as_millis() as u64,
                before: ring,
                after: None,
                at: now,
            }));
        }
    }

    pub(super) fn sample(&self, ring: u64) -> Option<Resume> {
        let mut r = self.resume.get()?;
        let elapsed = r.at.elapsed().as_micros() as u64;
        // Skip the command's own immediate status update.
        if r.after.is_none() && elapsed >= 4_000 {
            r.after = Some((ring, elapsed));
            self.resume.set(Some(r));
        }
        Some(r)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sample {
    pub ring: u64,
    pub resume: Option<Resume>,
    pub reading_us: u64,
    pub since_commit_us: u64,
    pub peak_file_us: u64,
    pub peak_read_us: u64,
    pub peak_outside_us: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn pause_keeps_the_first_delayed_sample_and_resets_on_next_pause() {
        let pauses = Pauses::default();
        pauses.change(false, 0);
        assert!(pauses.sample(10).is_none());
        pauses.change(true, 10);
        pauses
            .paused
            .set(Some(Instant::now() - Duration::from_secs(60)));
        let before = SystemTime::now();
        pauses.change(false, 352_800);
        let mut r = pauses.resume.get().unwrap();
        assert!(r.when >= before);
        assert!(r.paused_ms >= 60_000);
        assert_eq!(r.before, 352_800);
        assert_eq!(r.after, None);
        r.at -= Duration::from_millis(20);
        pauses.resume.set(Some(r));
        let after = pauses.sample(338_688).unwrap().after.unwrap();
        assert_eq!(after.0, 338_688);
        assert!(after.1 >= 20_000);
        assert_eq!(pauses.sample(250_000).unwrap().after, Some(after));
        pauses.change(true, 250_000);
        assert!(pauses.sample(352_800).is_none());
    }

    #[test]
    fn stalled_read_and_stalled_queue_are_distinct_and_peaks_drain() {
        // Backdate the markers to avoid depending on host scheduling.
        let timing = ReaderTiming {
            origin: Instant::now() - Duration::from_secs(2),
            ..Default::default()
        };
        timing.begin_read();
        timing.reading_since.store(1, Relaxed);
        let busy = timing.sample(0, None);
        assert!(busy.reading_us >= 2_000_000);
        assert_eq!(busy.peak_outside_us, 0);
        timing.end_read();
        let done = timing.sample(1, None);
        assert!(done.peak_read_us >= busy.reading_us);
        assert_eq!(done.reading_us, 0);
        timing.heartbeat.store(1, Relaxed);
        timing.queue_step(true);
        let stalled = timing.sample(42, None);
        assert!(stalled.peak_outside_us >= 2_000_000);
        assert_eq!(stalled.peak_read_us, 0);
        assert_ne!(timing.last_commit.load(Relaxed), 0);
        assert_eq!(timing.peak_outside_read.load(Relaxed), 0);
    }
}
