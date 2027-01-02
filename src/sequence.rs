//! Reader-side sequencing. Segment positions are source samples per channel (bits for DSD).
//! Only the feeder and control thread access the timeline. Device callbacks consume the ring.
use crate::audio::AudioFormat;
use crate::dsd::{DSD_SILENCE_BYTE, DsdFormat};
use crate::engine::Repeat;
use crate::player::TrackInfo;
use crate::reader::{self, DsdSource, PcmSource, Source, TrackRef, tags::TrackTags};
use anyhow::{Result, ensure};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone)]
pub struct Sequence(Arc<Mutex<Plan>>);

struct Plan {
    tracks: Vec<TrackRef>,
    first: usize,
    prepared: Option<Source>,
    repeat: Repeat,
    segments: VecDeque<Segment>,
    revision: u64,
    invalidated: bool,
    ended: bool,
    joins: u64,
}

#[derive(Clone)]
pub struct Segment {
    pub index: usize,
    pub start: u64,
    pub info: TrackInfo,
    samples: u64,
}

impl Sequence {
    pub fn new(tracks: &[TrackRef], first: usize, repeat: Repeat) -> Self {
        Self(Arc::new(Mutex::new(Plan {
            tracks: tracks.to_vec(),
            first,
            prepared: None,
            repeat,
            segments: VecDeque::new(),
            revision: 0,
            invalidated: false,
            ended: false,
            joins: 0,
        })))
    }

    pub fn prepare(&self, source: Source) {
        self.plan().prepared = Some(source);
    }

    fn plan(&self) -> MutexGuard<'_, Plan> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn describe(source: &Source, index: usize, start: u64, width: u64) -> Segment {
        let format = source.format();
        let (samples, hz) = match source {
            Source::Dsd { source, .. } => (source.sample_count(), source.format().rate.hz()),
            Source::Pcm(source) => (source.total_frames(), source.format().rate),
        };
        Segment {
            index,
            start,
            samples,
            info: TrackInfo {
                format,
                tags: source.tags().clone(),
                container: source.container(),
                total_frames: if format.dsd().is_some() {
                    samples.div_ceil(width)
                } else {
                    samples
                },
                duration: samples as f64 / f64::from(hz),
            },
        }
    }

    /// Open the audible occurrence for start/seek, discarding speculative successors.
    fn restart(&self, width: u64) -> Result<Source> {
        let mut plan = self.plan();
        let index = plan.segments.front().map_or(plan.first, |s| s.index);
        let source = match plan.prepared.take() {
            Some(source) => source,
            None => reader::open(&plan.tracks[index])?,
        };
        let segment = Self::describe(&source, index, 0, width);
        ensure!(segment.info.total_frames > 0, "empty audio track");
        plan.invalidated = false;
        plan.ended = false;
        plan.segments.clear();
        plan.segments.push_back(segment);
        Ok(source)
    }

    /// An incompatible or unreadable successor is opened by the worker after this run drains.
    fn successor(&self, format: AudioFormat, start: u64, width: u64) -> Option<Source> {
        loop {
            let (revision, index, track) = {
                let mut plan = self.plan();
                if plan.invalidated {
                    return None;
                }
                let last = plan.segments.back()?;
                let Some(index) = plan.repeat.next(last.index, plan.tracks.len()) else {
                    plan.ended = true;
                    return None;
                };
                (plan.revision, index, plan.tracks[index].clone())
            };
            // Parsing a disc may take time. Never hold up transport commands on this lock.
            let opened = reader::open(&track)
                .ok()
                .filter(|source| source.format() == format);
            let mut plan = self.plan();
            if plan.revision != revision {
                continue;
            }
            if let Some(source) = opened {
                let segment = Self::describe(&source, index, start, width);
                if segment.info.total_frames > 0 {
                    plan.segments.push_back(segment);
                    return Some(source);
                }
            }
            plan.ended = true;
            return None;
        }
    }

    // Only cached cue metadata is consulted here. Remap and publish the occurrence
    // under the queue lock so an edit cannot install a different successor halfway.
    fn continue_pcm(&self, source: &mut dyn PcmSource, start: u64) -> bool {
        let mut plan = self.plan();
        let Some(index) = plan
            .segments
            .back()
            .and_then(|last| plan.repeat.next(last.index, plan.tracks.len()))
        else {
            return false;
        };
        if plan.invalidated || !source.continue_cue(&plan.tracks[index]) {
            return false;
        }
        let format = source.format();
        let info = TrackInfo {
            format: AudioFormat::Pcm(format),
            tags: source.tags().clone(),
            container: source.container(),
            total_frames: source.total_frames(),
            duration: source.total_frames() as f64 / f64::from(format.rate),
        };
        plan.segments.push_back(Segment {
            index,
            start,
            samples: info.total_frames,
            info,
        });
        true
    }

    pub fn current(&self) -> Segment {
        self.plan().segments[0].clone()
    }

    pub fn joins(&self) -> u64 {
        self.plan().joins
    }

    pub fn locate(&self, samples: u64) -> Segment {
        let mut plan = self.plan();
        while plan.segments.get(1).is_some_and(|s| s.start <= samples) {
            plan.segments.pop_front();
            plan.joins += 1;
        }
        plan.segments[0].clone()
    }

    /// Remap occurrences, including identical tracks. Refill only if audio already read
    /// into the ring belongs to a successor the new queue no longer requests.
    pub fn edit(&self, tracks: &[TrackRef], previous: &[Option<usize>], repeat: Repeat) -> bool {
        self.edit_after(tracks, previous, repeat, 0)
            .expect("no protected successors")
            .is_some()
    }

    /// The last occurrence with at least one bit already handed to the output.
    /// Do not advance the visible playhead until the transfer completes.
    pub fn committed_index(&self, bits: u64) -> usize {
        let plan = self.plan();
        plan.segments
            .iter()
            .rev()
            .find(|s| s.start < bits)
            .unwrap_or(&plan.segments[0])
            .index
    }

    pub fn edit_after(
        &self,
        tracks: &[TrackRef],
        previous: &[Option<usize>],
        repeat: Repeat,
        committed: u64,
    ) -> Result<Option<u64>> {
        let mut plan = self.plan();
        let keep = plan
            .segments
            .iter()
            .take_while(|s| s.start < committed)
            .count()
            .max(1);
        let previous_next = plan
            .segments
            .back()
            .and_then(|s| plan.repeat.next(s.index, plan.tracks.len()));
        let mut last = None;
        let mut refill = false;
        for (position, segment) in plan.segments.iter_mut().enumerate() {
            let Some(index) = previous.iter().position(|&old| old == Some(segment.index)) else {
                ensure!(
                    position >= keep || committed == 0,
                    "queue removed a recording already submitted to USB"
                );
                refill = true;
                break;
            };
            if position >= keep
                && last.is_some_and(|last| repeat.next(last, tracks.len()) != Some(index))
            {
                refill = true;
                break;
            }
            segment.index = index;
            last = Some(index);
        }
        if plan.ended && !refill {
            let next = last.and_then(|index| repeat.next(index, tracks.len()));
            refill = match next {
                Some(index) => previous[index].is_none() || previous[index] != previous_next,
                None => false,
            };
        }
        if refill {
            plan.invalidated = true;
            plan.segments.truncate(keep);
        }
        plan.tracks = tracks.to_vec();
        plan.repeat = repeat;
        plan.revision += 1;
        Ok(refill.then(|| {
            let last = plan.segments.back().expect("active occurrence");
            ((last.start + last.samples) / 32).max(committed / 32)
        }))
    }

    /// Reconstruct just the unsubmitted suffix. A carrier word may straddle
    /// two recordings, so the offset inside the last occurrence is in bits.
    pub fn native_suffix(&self, frame: u64, expected: DsdFormat) -> Result<Box<dyn DsdSource>> {
        let (track, segment) = {
            let plan = self.plan();
            let last = plan.segments.back().expect("active occurrence");
            (plan.tracks[last.index].clone(), last.clone())
        };
        let Source::Dsd { source, planes } = reader::open(&track)? else {
            anyhow::bail!("source format changed during queue edit")
        };
        ensure!(
            source.format() == expected && source.sample_count() == segment.samples,
            "recording changed during queue edit"
        );
        let mut reader = DsdSequence {
            plan: self.clone(),
            source,
            planes,
            width: 32,
            pos: 0,
            available: 0,
            pending_error: None,
            consumed: 0,
            start: segment.start,
            ended: false,
        };
        let target = frame
            .checked_mul(32)
            .and_then(|v| v.checked_sub(segment.start))
            .ok_or_else(|| anyhow::anyhow!("edit before committed occurrence"))?;
        // If terminal padding is already on the wire, the appended track
        // starts at the next USB word, never inside the immutable pad.
        reader.start += target.saturating_sub(segment.samples);
        reader.position(target.min(segment.samples))?;
        let mut plan = self.plan();
        plan.invalidated = false;
        plan.ended = false;
        drop(plan);
        Ok(Box::new(reader))
    }

    pub fn source(&self, width: u64) -> Result<Source> {
        Ok(match self.restart(width)? {
            Source::Dsd { source, planes } => Source::of_dsd(Box::new(DsdSequence {
                plan: self.clone(),
                source,
                planes,
                width,
                pos: 0,
                available: 0,
                pending_error: None,
                consumed: 0,
                start: 0,
                ended: false,
            })),
            Source::Pcm(source) => Source::Pcm(Box::new(PcmSequence {
                plan: self.clone(),
                source,
                position: 0,
                track_start: 0,
                ended: false,
            })),
        })
    }
}

struct PcmSequence {
    plan: Sequence,
    source: Box<dyn PcmSource>,
    position: u64,
    track_start: u64,
    ended: bool,
}
impl PcmSource for PcmSequence {
    fn container(&self) -> &'static str {
        self.source.container()
    }
    fn tags(&self) -> &TrackTags {
        self.source.tags()
    }
    fn format(&self) -> crate::audio::PcmFormat {
        self.source.format()
    }
    fn total_frames(&self) -> u64 {
        self.source.total_frames()
    }
    fn chunk_frames(&self) -> usize {
        self.source.chunk_frames()
    }
    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize> {
        while !self.ended {
            let n = self.source.read(out)?;
            if n > 0 {
                self.position += n as u64;
                return Ok(n);
            }
            ensure!(
                self.position - self.track_start == self.source.total_frames(),
                "PCM source ended at an unexpected frame"
            );
            if self.plan.continue_pcm(self.source.as_mut(), self.position) {
                self.track_start = self.position;
                continue;
            }
            if let Some(Source::Pcm(source)) =
                self.plan
                    .successor(AudioFormat::Pcm(self.format()), self.position, 1)
            {
                self.track_start = self.position;
                self.source = source;
            } else {
                self.ended = true;
            }
        }
        Ok(0)
    }
    fn seek(&mut self, frame: u64) -> Result<u64> {
        let Source::Pcm(mut source) = self.plan.restart(1)? else {
            anyhow::bail!("source format changed during playback")
        };
        ensure!(
            source.format() == self.format(),
            "PCM format changed during playback"
        );
        self.position = source.seek(frame)?;
        self.track_start = 0;
        self.source = source;
        self.ended = false;
        Ok(self.position)
    }
}

const BLOCK: usize = 4096;

struct DsdSequence {
    plan: Sequence,
    source: Box<dyn DsdSource>,
    planes: Vec<Box<[u8]>>,
    width: u64,
    // Bit positions in the input block, this occurrence, and the whole stream.
    pos: usize,
    available: usize,
    pending_error: Option<anyhow::Error>,
    consumed: u64,
    start: u64,
    ended: bool,
}

/// Copy chronological MSB-first samples. Aligned recordings use a bulk byte copy.
fn copy_bits(src: &[u8], mut at: usize, dst: &mut [u8], mut to: usize, mut n: usize) {
    while n > 0 {
        let dest_bit = to % 8;
        let src_bit = at % 8;
        if dest_bit == 0 && n >= 8 {
            let bytes = n / 8;
            let source = &src[at / 8..];
            let dest = &mut dst[to / 8..to / 8 + bytes];
            if src_bit == 0 {
                dest.copy_from_slice(&source[..bytes]);
            } else {
                for (out, pair) in dest.iter_mut().zip(source.windows(2)) {
                    *out = (pair[0] << src_bit) | (pair[1] >> (8 - src_bit));
                }
            }
            at += bytes * 8;
            to += bytes * 8;
            n -= bytes * 8;
        } else {
            let take = n.min(8 - dest_bit).min(8 - src_bit);
            let shift = 8 - dest_bit - take;
            let mask = (u8::MAX >> (8 - take)) << shift;
            let bits = (src[at / 8] >> (8 - src_bit - take)) << shift;
            dst[to / 8] = (dst[to / 8] & !mask) | (bits & mask);
            at += take;
            to += take;
            n -= take;
        }
    }
}

impl DsdSequence {
    fn position(&mut self, bits: u64) -> Result<()> {
        let mut landed = self.source.seek(bits / 8)? * 8;
        ensure!(landed <= bits, "DSD reader overshot requested position");
        self.pos = 0;
        self.available = 0;
        while landed < bits {
            let n = self.source.read(&mut self.planes)?;
            ensure!(n > 0, "DSD source ended while seeking");
            self.available =
                (n * 8).min(self.source.sample_count().saturating_sub(landed) as usize);
            self.pos = (bits - landed).min(self.available as u64) as usize;
            ensure!(self.pos > 0, "empty DSD block while seeking");
            landed += self.pos as u64;
        }
        self.pending_error = None;
        self.consumed = bits;
        self.ended = false;
        Ok(())
    }

    fn refill(&mut self) -> Result<()> {
        let n = self.source.read(&mut self.planes)?;
        self.pos = 0;
        self.available =
            (n * 8).min(self.source.sample_count().saturating_sub(self.consumed) as usize);
        if self.available == 0 {
            ensure!(
                self.consumed > 0 || self.source.sample_count() == 0,
                "DSD source contains no readable samples"
            );
            ensure!(
                self.consumed == self.source.sample_count(),
                "DSD source ended after {} of {} samples",
                self.consumed,
                self.source.sample_count()
            );
            self.start += self.consumed;
            if let Some(Source::Dsd { source, planes }) =
                self.plan
                    .successor(AudioFormat::Dsd(self.format()), self.start, self.width)
            {
                self.source = source;
                self.planes = planes;
                self.consumed = 0;
            } else {
                self.ended = true;
            }
        }
        Ok(())
    }
}

impl DsdSource for DsdSequence {
    fn container(&self) -> &'static str {
        self.source.container()
    }
    fn tags(&self) -> &TrackTags {
        self.source.tags()
    }
    fn format(&self) -> DsdFormat {
        self.source.format()
    }
    fn total_bytes_per_channel(&self) -> u64 {
        self.source.total_bytes_per_channel()
    }
    fn sample_count(&self) -> u64 {
        self.source.sample_count()
    }
    fn chunk_bytes(&self) -> usize {
        BLOCK
    }
    fn read(&mut self, out: &mut [Box<[u8]>]) -> Result<usize> {
        if let Some(error) = self.pending_error.take() {
            return Err(error);
        }
        let mut filled = 0;
        while filled < BLOCK * 8 && !self.ended {
            if self.pos == self.available {
                if let Err(error) = self.refill() {
                    if filled == 0 {
                        return Err(error);
                    }
                    self.pending_error = Some(error);
                    break;
                }
                if self.available == 0 {
                    continue;
                }
            }
            let take = (self.available - self.pos).min(BLOCK * 8 - filled);
            for (src, dest) in self.planes.iter().zip(out.iter_mut()) {
                copy_bits(src, self.pos, dest, filled, take);
            }
            filled += take;
            self.pos += take;
            self.consumed += take as u64;
        }
        // Only the final carrier word can need padding. Both packers supply its whole
        // missing bytes. Complete a partial last byte here, including DSF sub-byte tails.
        let rem = filled % 8;
        if rem > 0 {
            let mask = u8::MAX >> rem;
            for plane in out {
                plane[filled / 8] = (plane[filled / 8] & !mask) | (DSD_SILENCE_BYTE & mask);
            }
        }
        Ok(filled.div_ceil(8))
    }
    fn seek(&mut self, bytes: u64) -> Result<u64> {
        // Initial bookmark seek can use the reader already validated at
        // open. A later seek may target a different audible occurrence.
        if self.consumed == 0
            && self.start == 0
            && !self.ended
            && self.pending_error.is_none()
            && !self.plan.plan().invalidated
        {
            let target = bytes.min(self.source.total_bytes_per_channel());
            self.position(target.saturating_mul(8).min(self.source.sample_count()))?;
            return Ok(target);
        }
        let Source::Dsd { source, planes } = self.plan.restart(self.width)? else {
            anyhow::bail!("source format changed during playback")
        };
        ensure!(
            source.format() == self.format(),
            "DSD format changed during playback"
        );
        let target = bytes.min(source.total_bytes_per_channel());
        self.start = 0;
        self.source = source;
        self.planes = planes;
        self.position(target.saturating_mul(8).min(self.source.sample_count()))?;
        Ok(target)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::reader::dsf::tests::{BLOCK as FILE_BLOCK, dsf_file};
    use std::{fs, path::Path};

    /// Generate two distinct channels, deliberately poison all unused container bits,
    /// and retain an independent chronological bit string per channel.
    pub fn fixture(
        dir: &Path,
        name: &str,
        bits: usize,
        rate: u32,
        seed: u8,
    ) -> (TrackRef, [Vec<u8>; 2]) {
        let blocks = bits.div_ceil(FILE_BLOCK * 8);
        let lsb = seed % 2 == 1;
        let mut file = dsf_file(if lsb { 1 } else { 8 }, bits as u64, blocks);
        file[56..60].copy_from_slice(&rate.to_le_bytes());
        let mut expected = [Vec::new(), Vec::new()];
        for (channel, plane) in expected.iter_mut().enumerate() {
            for byte in 0..blocks * FILE_BLOCK {
                let value = (byte as u8)
                    .wrapping_mul(37)
                    .wrapping_add(seed ^ (channel as u8 * 87));
                let at = 92
                    + byte / FILE_BLOCK * 2 * FILE_BLOCK
                    + channel * FILE_BLOCK
                    + byte % FILE_BLOCK;
                file[at] = if lsb { value.reverse_bits() } else { value };
                for bit in 0..8 {
                    if plane.len() < bits {
                        plane.push((value >> (7 - bit)) & 1);
                    }
                }
            }
        }
        let path = dir.join(name);
        fs::write(&path, file).unwrap();
        (TrackRef::file(path), expected)
    }

    pub fn joined_fixture(dir: &Path) -> (Vec<TrackRef>, [Vec<u8>; 2]) {
        let mut tracks = Vec::new();
        let mut expected = [Vec::new(), Vec::new()];
        for (i, bits) in [37, BLOCK * 8 + 11, 16].into_iter().enumerate() {
            let (track, planes) = fixture(
                dir,
                &format!("movement{i}.dsf"),
                bits,
                2_822_400,
                i as u8 + 29,
            );
            for (all, part) in expected.iter_mut().zip(planes) {
                all.extend(part);
            }
            tracks.push(track);
        }
        (tracks, expected)
    }

    #[test]
    fn opening_and_resuming_dsf_share_one_prepared_reader() {
        let dir = crate::test_dir::tempdir().unwrap();
        for width in [16, 32] {
            let (track, expected) = fixture(dir.path(), "prepared.dsf", 512, 11_289_600, 3);
            let run = Sequence::new(std::slice::from_ref(&track), 0, Repeat::Off);
            run.prepare(reader::open(&track).unwrap());
            // An additional pathname open would now fail.
            fs::remove_file(&track.path).unwrap();
            let mut reader = run.source(width).unwrap().into_dsd().unwrap();
            assert_eq!(reader.seek(12).unwrap(), 12);
            let mut planes = vec![vec![0; reader.chunk_bytes()].into_boxed_slice(); 2];
            assert_eq!(reader.read(&mut planes).unwrap(), 52);
            for (channel, bits) in expected.iter().enumerate() {
                for (i, bit) in bits[96..].iter().enumerate() {
                    assert_eq!((planes[channel][i / 8] >> (7 - i % 8)) & 1, *bit);
                }
            }
        }
    }

    #[test]
    fn dsf_capacity_and_duration_follow_samples_through_the_queue() {
        let dir = crate::test_dir::tempdir().unwrap();
        for n in [1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65, 97] {
            let (track, _) = fixture(dir.path(), "tail.dsf", n, 2_822_400, 1);
            let direct = reader::open(&track).unwrap();
            let expected = n as f64 / 2_822_400.0;
            assert_eq!(direct.total_frames(), n.div_ceil(16) as u64);
            assert_eq!(direct.duration_secs(), expected);
            for width in [16, 32] {
                let plan = Sequence::new(std::slice::from_ref(&track), 0, Repeat::Off);
                let queued = plan.source(width).unwrap();
                assert_eq!(queued.duration_secs(), expected);
                assert_eq!(plan.current().info.duration, expected);
                assert_eq!(plan.current().info.total_frames, (n as u64).div_ceil(width));
                assert_eq!(queued.into_dsd().unwrap().sample_count(), n as u64);
            }
        }
    }

    #[test]
    fn final_word_bookmark_round_trips_without_rounding_up_earlier_times() {
        for (rate, units) in [
            (176400.0_f64, 1_u64),
            (352800.0, 4),
            (705600.0, 1),
            (2822400.0, 4),
        ] {
            let boundary = 15 * units;
            let seconds = boundary as f64 / rate;
            for (time, expected) in [(seconds.next_down(), boundary - 1), (seconds, boundary)] {
                assert_eq!(crate::player::seek_to(0.0, time, rate, boundary), expected);
            }
        }
    }

    #[test]
    fn dsf_resume_partial_word_and_join_pad_only_the_end() {
        let dir = crate::test_dir::tempdir().unwrap();
        for seed in [1, 2] {
            for n in [1usize, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65, 97, 241, 481] {
                let (a, raw) = fixture(dir.path(), "first.dsf", n, 2_822_400, seed);
                let (b, next) = fixture(dir.path(), "next.dsf", 21, 2_822_400, seed + 1);
                for width in [16usize, 32] {
                    for joined in [false, true] {
                        let mut tracks = vec![a.clone()];
                        if joined {
                            tracks.push(b.clone());
                        }
                        let plan = Sequence::new(&tracks, 0, Repeat::Off);
                        let mut source = plan.source(width as u64).unwrap();
                        // The last two cases resume exactly at word 15. That
                        // timestamp can round down when multiplied by the rate.
                        let seconds = if n >= 241 {
                            (n - 1) as f64 / 2_822_400.0
                        } else {
                            (n as f64 - 0.5) / 2_822_400.0
                        };
                        let start = (n - 1) / width * width;
                        let mut wire = vec![];
                        if width == 16 {
                            let word = crate::player::seek_to(
                                0.0,
                                seconds,
                                176400.0,
                                source.total_frames().saturating_sub(1),
                            );
                            assert_eq!(word as usize * width, start, "DoP resume at {n} bits");
                            assert_eq!(source.seek(word).unwrap(), word);
                            let mut samples = vec![];
                            while source.read(&mut samples).unwrap() != 0 {}
                            for word in samples {
                                wire.extend((word as u16).to_be_bytes());
                            }
                        } else {
                            let mut dsd = source.into_dsd().unwrap();
                            let byte = crate::player::seek_to(
                                0.0,
                                seconds,
                                352800.0,
                                dsd.total_bytes_per_channel() - 1,
                            );
                            assert_eq!(dsd.seek(byte / 4 * 4).unwrap(), (start / 8) as u64);
                            let mut planes = vec![vec![0; dsd.chunk_bytes()].into_boxed_slice(); 2];
                            loop {
                                let count = dsd.read(&mut planes).unwrap();
                                if count == 0 {
                                    break;
                                }
                                crate::native::pack_planes(
                                    &[&planes[0][..count], &planes[1][..count]],
                                    &mut wire,
                                );
                            }
                        }
                        for ch in 0..2 {
                            let mut bits = raw[ch][start..].to_vec();
                            if joined {
                                bits.extend_from_slice(&next[ch]);
                            }
                            while bits.len() % width != 0 {
                                bits.push((0x69 >> (7 - bits.len() % 8)) & 1);
                            }
                            let slot = width / 8;
                            let actual: Vec<_> = wire
                                .chunks_exact(2 * slot)
                                .flat_map(|f| &f[ch * slot..(ch + 1) * slot])
                                .flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1))
                                .collect();
                            assert_eq!(actual, bits, "{width} bits, {n} samples, channel {ch}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn native_subslots_are_the_exact_concatenated_bits_at_unaligned_seams() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (tracks, expected) = joined_fixture(dir.path());
        let run = Sequence::new(&tracks, 0, Repeat::Off);
        let mut source = run.source(32).unwrap().into_dsd().unwrap();
        let mut planes = vec![vec![0xa5; source.chunk_bytes()].into_boxed_slice(); 2];
        let mut wire = Vec::new();
        loop {
            let n = source.read(&mut planes).unwrap();
            if n == 0 {
                break;
            }
            crate::native::pack_planes(&[&planes[0][..n], &planes[1][..n]], &mut wire);
        }
        assert_eq!(wire.len(), expected[0].len() / 32 * 8);
        for (ch, expected) in expected.into_iter().enumerate() {
            let bits = wire
                .chunks_exact(8)
                .flat_map(|frame| {
                    frame[ch * 4..ch * 4 + 4]
                        .iter()
                        .flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1))
                })
                .collect::<Vec<_>>();
            assert_eq!(bits, expected);
        }
        assert_eq!(run.locate(32).index, 0);
        assert_eq!(run.locate(64).index, 1);
        assert_eq!(run.locate(32_832).index, 2);
        assert_eq!(run.joins(), 2);
    }

    #[test]
    fn incompatible_or_missing_successor_drains_the_previous_payload() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (first, _) = fixture(dir.path(), "one.dsf", 33, 2_822_400, 1);
        let (fast, _) = fixture(dir.path(), "fast.dsf", 64, 11_289_600, 2);
        for next in [fast, TrackRef::file(dir.path().join("missing"))] {
            let run = Sequence::new(&[first.clone(), next], 0, Repeat::Off);
            let mut src = run.source(16).unwrap();
            let mut payload = vec![];
            assert_eq!(src.read(&mut payload).unwrap(), 3);
            assert_eq!(src.read(&mut payload).unwrap(), 0);
            assert_eq!(run.locate(48).index, 0);
            assert_eq!(run.joins(), 0);
        }
    }

    #[test]
    fn repeat_wraps_and_seeking_targets_the_rendered_occurrence() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (a, _) = fixture(dir.path(), "a.dsf", 16_384, 2_822_400, 10);
        let (b, _) = fixture(dir.path(), "b.dsf", 16_384, 2_822_400, 20);
        let run = Sequence::new(&[a, b], 1, Repeat::Queue);
        let mut src = run.source(16).unwrap();
        let mut data = Vec::new();
        assert_eq!(src.read(&mut data).unwrap(), 2048);
        assert_eq!(run.locate(16_383).index, 1);
        assert_eq!(run.locate(16_384).index, 0);
        src.read(&mut Vec::new()).unwrap(); // read ahead into another occurrence
        assert_eq!(src.seek(0).unwrap(), 0);
        data.clear();
        src.read(&mut data).unwrap();
        assert_eq!(data[0] >> 8, 10);
        assert_eq!(run.locate(0).index, 0);
    }

    #[test]
    fn queue_edits_keep_duplicate_occurrences_and_invalidate_stale_prefetch() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (a, _) = fixture(dir.path(), "a.dsf", 160, 2_822_400, 8);
        let (b, _) = fixture(dir.path(), "b.dsf", 160, 2_822_400, 18);
        let tracks = vec![a.clone(), a.clone(), b.clone()];
        let run = Sequence::new(&tracks, 0, Repeat::Off);
        let mut src = run.source(16).unwrap();
        src.read(&mut Vec::new()).unwrap();
        assert_eq!(run.locate(170).index, 1);
        assert!(!run.edit(&[a.clone(), b.clone()], &[Some(1), Some(2)], Repeat::Off));
        assert_eq!(run.locate(170).index, 0);
        assert!(run.edit(&[a.clone(), a, b], &[Some(0), None, Some(1)], Repeat::Off));
        src.seek(0).unwrap();
        src.read(&mut Vec::new()).unwrap();
        assert_eq!(run.locate(160).index, 1);
        assert!(run.edit(&tracks, &[Some(0), Some(1), Some(2)], Repeat::Track));
        src.seek(0).unwrap();
        src.read(&mut Vec::new()).unwrap();
        assert_eq!(run.locate(320).index, 1);
    }

    #[test]
    fn contiguous_flac_cue_spans_keep_the_decoder_and_split_block_samples() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("side.flac");
        fs::write(&path, include_bytes!("../tests/fixtures/cue-blocks.flac")).unwrap();
        let cue = dir.path().join("side.cue");
        fs::write(&cue, "FILE \"side.flac\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:01\n TRACK 03 AUDIO\n INDEX 01 00:00:02\n").unwrap();
        let tracks = reader::tracks_of(&cue).unwrap();
        let run = Sequence::new(&tracks, 0, Repeat::Off);
        let mut source = run.source(1).unwrap();
        // The open descriptor is still readable; reopening the file would fail.
        fs::rename(path, dir.path().join("moved.flac")).unwrap();
        let mut samples = Vec::new();
        while source.read(&mut samples).unwrap() != 0 {}
        let expected: Vec<_> = (0..1536)
            .flat_map(|frame| [(13 * frame - 10_000) << 8, (12_000 - 7 * frame) << 8])
            .collect();
        assert_eq!(samples, expected);
        assert_eq!(run.locate(588).index, 1);
        assert_eq!(run.locate(1176).index, 2);
    }

    #[test]
    fn pcm_queue_reuses_source_rate_and_preserves_every_stereo_sample() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("ramp.flac");
        fs::write(&path, include_bytes!("../tests/fixtures/stereo-ramp.flac")).unwrap();
        let a = TrackRef::file(path);
        let (dsd, _) = fixture(dir.path(), "next.dsf", 128, 2_822_400, 2);
        let run = Sequence::new(&[a.clone(), a, dsd], 0, Repeat::Off);
        let mut src = run.source(16).unwrap();
        let mut actual = Vec::new();
        while src.read(&mut actual).unwrap() > 0 {}
        let expected: Vec<i32> = (0..128)
            .flat_map(|i| {
                let n = i % 64;
                [(n * 13 - 400) << 8, (500 - n * 7) << 8]
            })
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(run.locate(63).index, 0);
        let second = run.locate(64);
        assert_eq!(second.index, 1);
        assert_eq!(second.info.total_frames, 64);
        assert_eq!(run.locate(128).index, 1);
        assert_eq!(src.seek(37).unwrap(), 37);
        let mut suffix = Vec::new();
        assert_eq!(src.read(&mut suffix).unwrap(), 27);
        assert_eq!(suffix, expected[(64 + 37) * 2..]);
    }

    #[test]
    fn flac_seek_into_a_short_final_block_joins_the_next_track_at_the_right_sample() {
        // Fixed blocks of 64 and 32 stereo frames, with a seek point at frame 64.
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stereo-ramp-seek.flac");
        let track = TrackRef::file(path);
        let run = Sequence::new(&[track.clone(), track], 0, Repeat::Off);
        let mut src = run.source(1).unwrap();
        assert_eq!(src.seek(75).unwrap(), 75);
        let mut actual = Vec::new();
        while src.read(&mut actual).unwrap() > 0 {}
        let expected: Vec<_> = (75..96)
            .chain(0..96)
            .flat_map(|n| [(n * 13 - 400) << 8, (500 - n * 7) << 8])
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(run.locate(95).index, 0);
        assert_eq!(run.locate(96).index, 1);
    }

    #[test]
    fn a_seek_inside_a_dsf_block_starts_at_the_requested_carrier_frame() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (track, expected) = fixture(dir.path(), "seek.dsf", 1024, 2_822_400, 8);
        let run = Sequence::new(&[track], 0, Repeat::Off);
        let mut src = run.source(16).unwrap();
        assert_eq!(src.seek(3).unwrap(), 3);
        let mut words = Vec::new();
        assert_eq!(src.read(&mut words).unwrap(), 61);
        let bits: Vec<u8> = words
            .chunks_exact(2)
            .flat_map(|w| (0..16).rev().map(move |i| ((w[0] >> i) & 1) as u8))
            .collect();
        assert_eq!(bits, expected[0][48..]);
    }

    #[test]
    fn seek_in_a_cue_movement_preserves_both_channels_through_the_next_join() {
        for (rate, width) in [(2_822_400, 16), (11_289_600, 32)] {
            let dir = crate::test_dir::tempdir().unwrap();
            let cue_tick = rate as usize / 75;
            let bits = cue_tick * 2 + 99;
            let (_, expected) = fixture(dir.path(), "side.dsf", bits, rate, 17);
            let cue = dir.path().join("side.cue");
            fs::write(
                &cue,
                concat!(
                    "FILE \"side.dsf\" WAVE\n",
                    "  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n",
                    "  TRACK 02 AUDIO\n    INDEX 01 00:00:01\n",
                    "  TRACK 03 AUDIO\n    INDEX 01 00:00:02\n",
                ),
            )
            .unwrap();
            let tracks = reader::tracks_of(&cue).unwrap();
            assert_eq!(tracks.len(), 3);
            let run = Sequence::new(&tracks, 0, Repeat::Off);
            let mut src = run.source(width).unwrap().into_dsd().unwrap();
            let mut planes = vec![vec![0; src.chunk_bytes()].into_boxed_slice(); 2];
            while src.read(&mut planes).unwrap() > 0 {}
            assert_eq!(run.locate(cue_tick as u64).index, 1);

            let offset = width * 3 / 8;
            assert_eq!(src.seek(offset).unwrap(), offset);
            let mut tail = [Vec::new(), Vec::new()];
            loop {
                let n = src.read(&mut planes).unwrap();
                if n == 0 {
                    break;
                }
                for (bytes, plane) in tail.iter_mut().zip(&planes) {
                    bytes.extend_from_slice(&plane[..n]);
                }
            }
            let start = cue_tick + offset as usize * 8;
            for (bytes, original) in tail.iter().zip(expected) {
                assert_eq!(bytes.len(), (bits - start).div_ceil(8));
                let actual: Vec<_> = bytes
                    .iter()
                    .flat_map(|b| (0..8).rev().map(move |bit| (b >> bit) & 1))
                    .take(bits - start)
                    .collect();
                assert_eq!(actual, original[start..]);
            }
            assert_eq!(run.locate(cue_tick as u64 - 1).index, 1);
            assert_eq!(run.locate(cue_tick as u64).index, 2);
        }
    }

    fn dst_image(frame: &[u8]) -> Vec<u8> {
        assert!(frame.len() <= 2048 - 7);
        let mut image = vec![0u8; 524 * 2048];
        let mut put = |sector: usize, offset: usize, data: &[u8]| {
            let start = sector * 2048 + offset;
            image[start..start + data.len()].copy_from_slice(data);
        };
        put(510, 0, b"SACDMTOC");
        put(510, 64, &520u32.to_be_bytes());
        put(510, 84, &3u16.to_be_bytes());
        put(520, 0, b"TWOCHTOC");
        put(520, 20, &[4]);
        put(520, 32, &[2]);
        put(520, 69, &[1]);
        put(521, 0, b"SACDTRL1");
        put(521, 8, &523u32.to_be_bytes());
        put(521, 1028, &1u32.to_be_bytes());
        put(522, 0, b"SACDTRL2");
        put(522, 1030, &[1]);
        let head = 0x90 | (frame.len() >> 8) as u8;
        put(523, 0, &[0x25, head, frame.len() as u8, 0, 0, 0, 4]);
        put(523, 7, frame);
        image
    }

    #[test]
    fn matching_sacd_and_dsf_join_in_both_directions() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("one.iso");
        let frame = include_bytes!("../tests/fixtures/stereo-termination.dst");
        fs::write(&path, dst_image(frame)).unwrap();
        let iso = TrackRef::of_disc(path, 1);
        let (dsf, expected) = fixture(dir.path(), "two.dsf", 64, 2_822_400, 9);
        for width in [16, 32] {
            let run = Sequence::new(&[iso.clone(), dsf.clone(), iso.clone()], 0, Repeat::Off);
            let mut src = run.source(width).unwrap().into_dsd().unwrap();
            let mut planes = vec![vec![0; src.chunk_bytes()].into_boxed_slice(); 2];
            let mut offset = 0;
            loop {
                let n = src.read(&mut planes).unwrap();
                if n == 0 {
                    break;
                }
                for (ch, period) in [72, 167].into_iter().enumerate() {
                    for bit in 0..n * 8 {
                        let pos = offset + bit;
                        let value = if (37_632..37_696).contains(&pos) {
                            expected[ch][pos - 37_632]
                        } else {
                            let sample = if pos < 37_632 {
                                pos + 1
                            } else {
                                pos - 37_696 + 1
                            };
                            ((sample - sample / period) & 1) as u8
                        };
                        assert_eq!((planes[ch][bit / 8] >> (7 - bit % 8)) & 1, value);
                    }
                }
                offset += n * 8;
            }
            assert_eq!(offset, 2 * 37_632 + 64);
            assert_eq!(run.locate(37_631).index, 0);
            assert_eq!(run.locate(37_632).index, 1);
            assert_eq!(run.locate(37_695).index, 1);
            assert_eq!(run.locate(37_696).index, 2);
            assert_eq!(run.joins(), 2);
        }
    }

    #[test]
    fn terminated_dst_survives_a_seek_and_gapless_join() {
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("tail.iso");
        let frame = include_bytes!("../tests/fixtures/stereo-termination.dst");
        fs::write(&path, dst_image(frame)).unwrap();
        let track = TrackRef::of_disc(path, 1);
        for width in [16, 32] {
            let run = Sequence::new(&[track.clone(), track.clone()], 0, Repeat::Off);
            let mut src = run.source(width).unwrap().into_dsd().unwrap();
            let mut planes = vec![vec![0; src.chunk_bytes()].into_boxed_slice(); 2];
            assert_eq!(src.seek(4).unwrap(), 4);
            let mut offset = 32;
            loop {
                let n = src.read(&mut planes).unwrap();
                if n == 0 {
                    break;
                }
                for (plane, period) in planes.iter().zip([72, 167]) {
                    for i in 0..n * 8 {
                        let sample = (offset + i) % 37_632 + 1;
                        let expected = ((sample - sample / period) & 1) as u8;
                        assert_eq!((plane[i / 8] >> (7 - i % 8)) & 1, expected);
                    }
                }
                offset += n * 8;
            }
            assert_eq!(offset, 2 * 37_632);
            assert_eq!(run.locate(37_631).index, 0);
            assert_eq!(run.locate(37_632).index, 1);
            assert_eq!(run.joins(), 1);
        }
    }

    #[test]
    fn a_bad_dst_packet_cannot_escape_as_payload() {
        // Check the full packet first to distinguish decoder and TOC failures.
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("one.iso");
        let frame = include_bytes!("../tests/fixtures/stereo-predictor.dst");
        let mut image = dst_image(frame);
        for len in [frame.len(), 2, frame.len() - 1, frame.len() - 3] {
            image[523 * 2048 + 2] = len as u8;
            fs::write(&path, &image).unwrap();
            let track = TrackRef::of_disc(path.clone(), 1);
            let run = Sequence::new(&[track], 0, Repeat::Off);
            let mut src = run.source(16).unwrap();
            let mut out = Vec::new();
            if len == frame.len() {
                while src.read(&mut out).unwrap() > 0 {}
                assert_eq!(out.len(), 4704);
                assert_eq!(out[..2], [0xaaaa, 0xaaaa]);
            } else {
                let error = src.read(&mut out).unwrap_err();
                assert!(format!("{error:#}").contains("truncated DST"));
                assert!(out.is_empty());
            }
        }
    }

    #[test]
    fn truncated_declared_payload_reports_failure() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (a, _) = fixture(dir.path(), "short.dsf", 256, 2_822_400, 1);
        let run = Sequence::new(std::slice::from_ref(&a), 0, Repeat::Off);
        let mut src = run.source(16).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&a.path)
            .unwrap()
            .set_len(108)
            .unwrap();
        assert!(run.source(16).is_err());
        let mut prefix = Vec::new();
        assert_eq!(src.read(&mut prefix).unwrap(), 4);
        assert!(src.read(&mut prefix).is_err());
        assert_eq!(prefix.len(), 8);
    }
}
