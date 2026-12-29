//! Measure completed file reads below the DSF/DFF buffer, only on native
//! feeder threads. No paths, audio data or additional reads are retained.
use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom};
use std::time::Instant;

thread_local! {
    static PEAK_US: Cell<Option<u64>> = const { Cell::new(None) };
}

pub(crate) fn begin() {
    PEAK_US.set(Some(0));
}

pub(crate) fn finish() -> u64 {
    PEAK_US.take().unwrap_or_default()
}

pub(super) struct TimedFile<T>(pub T);

impl<T: Read> Read for TimedFile<T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(peak) = PEAK_US.get() else {
            return self.0.read(buf);
        };
        let start = Instant::now();
        let result = self.0.read(buf);
        // Round up. Zero means no underlying file read was observed.
        let us = start.elapsed().as_nanos().div_ceil(1000) as u64;
        PEAK_US.set(Some(peak.max(us.max(1))));
        result
    }
}

impl<T: Seek> Seek for TimedFile<T> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};
    use std::time::Duration;

    #[test]
    fn only_underlying_reads_are_timed_and_bytes_are_unchanged() {
        struct Slow(Cursor<[u8; 4]>);
        impl Read for Slow {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                std::thread::sleep(Duration::from_millis(12));
                self.0.read(buf)
            }
        }
        let mut file = BufReader::with_capacity(4, TimedFile(Slow(Cursor::new([1, 2, 3, 4]))));
        let mut bytes = [0; 4];
        begin();
        file.read_exact(&mut bytes[..2]).unwrap();
        assert!(finish() >= 10_000);
        begin();
        file.read_exact(&mut bytes[2..]).unwrap();
        assert_eq!(finish(), 0);
        assert_eq!(bytes, [1, 2, 3, 4]);
    }
}
