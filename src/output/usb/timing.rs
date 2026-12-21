//! Aggregate repeated observations in preallocated memory while claiming.
//! All timestamps are relative to the start of an explicit native acquisition.
use std::{fmt::Write, time::Instant};

struct Row {
    attempt: u32,
    event: &'static str,
    lane: &'static str,
    value: i32,
    first: u128,
    last: u128,
    count: u32,
}

pub(super) struct Timing {
    start: Instant,
    attempt: u32,
    offset: usize,
    rows: Vec<Row>,
    dropped: u32,
}

impl Timing {
    pub fn new(start: Instant) -> Self {
        Self {
            start,
            attempt: 0,
            offset: 0,
            rows: Vec::with_capacity(256),
            dropped: 0,
        }
    }
    pub fn begin(&mut self, attempt: u32) {
        self.attempt = attempt;
        self.offset = self.rows.len();
        self.device("attempt", 0);
    }
    pub fn device(&mut self, event: &'static str, value: i32) {
        self.mark("device", event, value);
    }
    pub fn mark(&mut self, lane: &'static str, event: &'static str, value: i32) {
        let now = self.start.elapsed().as_micros();
        if let Some(row) = self.rows[self.offset..]
            .iter_mut()
            .find(|r| r.event == event && r.lane == lane && r.value == value)
        {
            row.last = now;
            row.count += 1;
        } else if self.rows.len() < self.rows.capacity() {
            self.rows.push(Row {
                attempt: self.attempt,
                event,
                lane,
                value,
                first: now,
                last: now,
                count: 1,
            });
        } else {
            self.dropped += 1;
        }
    }
    pub fn report(&self, result: &str) -> String {
        let mut out = format!(
            "claim={result} elapsed_us={} dropped={}\nattempt lane event value first_us last_us count\n",
            self.start.elapsed().as_micros(),
            self.dropped
        );
        for row in &self.rows {
            let _ = writeln!(
                out,
                "{} {} {} 0x{:08x} {} {} {}",
                row.attempt, row.lane, row.event, row.value, row.first, row.last, row.count
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attempts_interfaces_and_results_are_independent() {
        let mut trace = Timing::new(Instant::now());
        trace.begin(1);
        for _ in 0..1000 {
            trace.mark("control", "open", -1);
        }
        trace.mark("streaming", "open", 0);
        trace.mark("control", "open", 0);
        trace.begin(2);
        trace.mark("control", "open", -1);
        let report = trace.report("failed");
        assert!(report.contains("1 streaming open 0x00000000"));
        assert!(report.contains("2 control open 0xffffffff"));
        assert_eq!(trace.rows[1].count, 1000);
        assert_eq!(trace.rows.len(), 6);
        assert_eq!(trace.dropped, 0);
    }
}
