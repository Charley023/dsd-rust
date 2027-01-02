//! Control-thread timing for native USB and Core Audio transitions. One monotonic
//! origin per process also permits comparisons across Stop and an explicit retry.
use std::collections::VecDeque;
use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use super::{SESSION, prune, timestamp, utc, write_private};

const CAPACITY: usize = 512;

#[derive(Default)]
struct Events {
    lines: VecDeque<String>,
    dropped: u64,
}

impl Events {
    fn push(&mut self, line: String) {
        if self.lines.len() == CAPACITY {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(line);
    }
}

pub(super) struct Timeline {
    origin: Instant,
    utc_ms: u128,
    events: Mutex<Events>,
}

impl Timeline {
    pub(super) fn new() -> Self {
        Self {
            origin: Instant::now(),
            utc_ms: timestamp(),
            events: Mutex::default(),
        }
    }
}

// Callers supply fixed labels and numeric observations, never paths, UIDs or track names.
pub(crate) fn record(event: fmt::Arguments<'_>) {
    let Some(session) = SESSION.get() else { return };
    let timeline = &session.handover;
    let at = timeline.origin.elapsed().as_micros();
    if let Ok(mut events) = timeline.events.lock() {
        events.push(format!("{at} {event}\n"));
    }
}

pub(super) fn flush(reason: &str) {
    let Some(session) = SESSION.get() else { return };
    let timeline = &session.handover;
    let pending = {
        let Ok(mut events) = timeline.events.lock() else {
            return;
        };
        if events.lines.is_empty() {
            return;
        }
        std::mem::take(&mut *events)
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let now = timestamp();
    let pid = std::process::id();
    let path = session
        .directory
        .join(format!("DSD-Handover-{now}-{pid}-{seq}.log"));
    let mut text = format!(
        "Handover v1 pid={pid} sequence={seq} origin_utc={} saved_utc={} reason={reason} dropped={}\nus_since_origin event fields\n",
        utc(timeline.utc_ms),
        utc(now),
        pending.dropped
    );
    text.extend(pending.lines);
    if let Err(error) =
        write_private(&path, text.as_bytes()).and_then(|()| prune(&session.directory))
    {
        eprintln!("Could not save or rotate handover trace: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_is_explicit_and_retains_latest_results() {
        let mut events = Events::default();
        for i in 0..CAPACITY + 3 {
            events.push(i.to_string());
        }
        assert_eq!(events.lines.len(), CAPACITY);
        assert_eq!(events.dropped, 3);
        assert_eq!(events.lines[0], "3");
        assert_eq!(events.lines.back().unwrap(), &(CAPACITY + 2).to_string());
    }
}
