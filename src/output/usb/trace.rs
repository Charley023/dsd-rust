//! The USB thread writes fixed-size rows to its own
//! preallocated buffer. The reporting worker renders it after stream teardown.
use super::sys;
use std::fmt::Write;
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 8192;
pub(super) const NONE: usize = usize::MAX;

#[derive(Clone, Copy, Default)]
struct Row {
    ticks: u64,
    event: &'static str,
    slot: usize,
    frame: u64,
    value: u64,
    status: i32,
    pending: u32,
}

pub(crate) struct Trace {
    rows: Vec<Row>,
    total: u64,
    frames: [u64; super::stream::NUM_SLOTS],
    pub(super) pending: u32,
    rate: u64,
    anchor: u64,
    unix_us: u128,
}

// The empty replacement used at teardown must not allocate. Arrays longer
// than 32 elements cannot derive Default on the supported toolchain.
impl Default for Trace {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            total: 0,
            frames: [0; super::stream::NUM_SLOTS],
            pending: 0,
            rate: 0,
            anchor: 0,
            unix_us: 0,
        }
    }
}

fn ticks(at: sys::AbsoluteTime) -> u64 {
    (u64::from(at.hi) << 32) | u64::from(at.lo)
}

fn now() -> u64 {
    // SAFETY: this read-only monotonic clock takes no arguments.
    unsafe { sys::mach_absolute_time() }
}

impl Trace {
    pub(super) fn new(rate: u64) -> Self {
        Self {
            rows: vec![Row::default(); LIMIT],
            rate,
            ..Self::default()
        }
    }

    #[inline]
    pub(super) fn mark(
        &mut self,
        event: &'static str,
        slot: usize,
        frame: u64,
        value: u64,
        status: i32,
    ) {
        self.rows[self.total as usize % LIMIT] = Row {
            ticks: now(),
            event,
            slot,
            frame,
            value,
            status,
            pending: self.pending,
        };
        self.total += 1;
    }

    pub(super) fn write(&mut self, slot: usize, frame: u64, status: i32) {
        if status == 0 {
            self.frames[slot] = frame;
            self.pending += 1;
        }
        self.mark("write_end", slot, frame, 0, status);
    }

    pub(super) fn complete(&mut self, slot: usize, at: sys::AbsoluteTime, status: i32) {
        self.pending = self.pending.saturating_sub(1);
        self.mark("callback", slot, self.frames[slot], ticks(at), status);
    }

    pub(super) fn bus(&mut self, frame: u64, at: sys::AbsoluteTime, status: i32) {
        self.mark("bus", NONE, frame, ticks(at), status);
    }

    // Called once outside the callback, prior to aborting the pipes.
    pub(super) fn anchor(&mut self) {
        self.anchor = now();
        self.unix_us = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
    }

    pub(crate) fn append(&self, text: &mut String) {
        let mut base = sys::mach_timebase_info_data_t::default();
        // SAFETY: this is a writable, correctly sized result structure.
        unsafe {
            sys::mach_timebase_info(&mut base);
        }
        let _ = writeln!(
            text,
            "\nUSB-Timing v1 carrier_hz={} events={} retained={} anchor_ticks={} anchor_unix_us={} ns_per_tick={}/{}",
            self.rate,
            self.total,
            self.total.min(LIMIT as u64),
            self.anchor,
            self.unix_us,
            base.numer,
            base.denom
        );
        let _ = writeln!(text, "ticks event slot frame value status output_pending");
        for i in self.total.saturating_sub(LIMIT as u64)..self.total {
            let row = self.rows[i as usize % LIMIT];
            let _ = write!(text, "{} {} ", row.ticks, row.event);
            if row.slot == NONE {
                text.push('-');
            } else {
                let _ = write!(text, "{}", row.slot);
            }
            let _ = writeln!(
                text,
                " {} {} {:#010x} {}",
                row.frame, row.value, row.status, row.pending
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_history_keeps_the_failure_in_order() {
        let mut trace = Trace::new(705600);
        let original = trace.rows.as_ptr();
        for frame in 0..(LIMIT as u64 * 3 + 1) {
            trace.mark("fill", 0, frame, 128, 0);
        }
        assert_eq!(original, trace.rows.as_ptr());
        assert_eq!(trace.rows.len(), LIMIT);
        let mut text = String::new();
        trace.append(&mut text);
        let rows: Vec<_> = text
            .lines()
            .filter(|line| line.contains(" fill "))
            .collect();
        assert_eq!(rows.len(), LIMIT);
        assert_eq!(rows[0].split_whitespace().nth(3), Some("16385"));
        assert_eq!(
            rows.last().unwrap().split_whitespace().nth(3),
            Some("24576")
        );
    }

    #[test]
    fn retries_and_bus_samples_are_distinguishable() {
        let mut trace = Trace::new(705600);
        let at = sys::AbsoluteTime { hi: 1, lo: 17 };
        trace.bus(45287745, at, 0);
        trace.write(3, 45287694, -1);
        trace.write(3, 45287694, sys::kIOReturnIsoTooOld);
        assert_eq!(trace.pending, 0);
        trace.write(4, 45287790, 0);
        trace.complete(4, at, 0);
        let mut text = String::new();
        trace.append(&mut text);
        assert!(text.contains(" bus - 45287745 4294967313 0x00000000"));
        assert!(text.contains(" write_end 3 45287694 0 0xffffffff"));
        assert!(text.contains(" write_end 3 45287694 0 0xe00002ee"));
        assert!(text.contains(" write_end 4 45287790 0 0x00000000 1"));
        assert!(text.contains(" callback 4 45287790 4294967313 0x00000000 0"));
    }
}
