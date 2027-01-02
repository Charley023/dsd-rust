//! Playing one file over the native DSD path.
//!
//! This is the DoP session's sibling: a reader thread packs planar DSD into native subslots
//! and a ring feeds the isochronous engine. It exists separately because the two carry
//! different units -- DoP queues 24-bit words, native queues raw bytes.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rtrb::{Producer, RingBuffer};

use crate::dsd::DsdFormat;
use crate::native;
use crate::output::stream::PlaybackState;
use crate::output::usb::descriptors::NativeDsd;
use crate::output::usb::device::{Dac, Held};
use crate::output::usb::stream::{NativeStream, PREFILL_MS};
use crate::player::{DeviceInfo, PARK, PREFILL_TIMEOUT, Progress, SeekPosition, Target, seek_to};
use crate::reader::DsdSource;
use crate::sequence::Sequence;

/// Let already submitted audio drain and preserve the original 22 ms silence margin.
const TAIL: Duration = Duration::from_millis(super::stream::WINDOW_MS + 22);
/// Smallest ring worth having, whatever `--buffer-ms` says.
const MIN_RING: usize = 1 << 16;

fn minimum_prefill(rate: u32) -> u64 {
    (u64::from(rate) * PREFILL_MS).div_ceil(1000)
}

// A sleeping source took about 965 ms to return the first read after resume.
// Extra capacity must not make Play or Seek wait for a larger prefill.
const DEFAULT_READER_MS: u32 = 1_500;

pub(super) struct ReaderBuffer {
    pub(super) frames: u64,
    startup: u64,
    seek: u64,
}

impl ReaderBuffer {
    pub(super) fn new(rate: u32, frame_bytes: usize, override_ms: Option<u32>) -> Self {
        let minimum = minimum_prefill(rate);
        let ms = override_ms.unwrap_or(DEFAULT_READER_MS);
        let frames = (u64::from(rate) * u64::from(ms) / 1000)
            .max(minimum)
            .max(MIN_RING.div_ceil(frame_bytes) as u64);
        // Preserve the proportional prefill for explicit --buffer-ms values.
        let (startup, seek) = match override_ms {
            Some(_) => ((frames / 2).max(minimum), (frames / 4).max(minimum)),
            None => (minimum, minimum),
        };
        Self {
            frames,
            startup,
            seek,
        }
    }
}

#[derive(Debug, Default)]
struct FeedState {
    timing: super::refill::ReaderTiming,
    frames_written: AtomicU64,
    finished: Arc<AtomicBool>,
    /// Set to park the reader, so a seek can take the source and drop the queue knowing
    /// nothing from the old position is still on its way.
    seeking: AtomicBool,
}

/// What a native session is playing and where.
pub struct NativeInfo {
    pub name: String,
    pub format: DsdFormat,
    pub frame_rate: u32,
    /// Exact DSD length per channel, excluding any terminal silence.
    pub samples: u64,
}

impl NativeInfo {
    const fn total_frames(&self) -> u64 {
        self.samples.div_ceil(8 * native::BYTES_PER_SUBSLOT as u64)
    }
}

/// The reader thread filling the ring, stopped and joined when this is dropped.
///
/// It owns its own stop flag rather than sharing the caller's: the caller's carries a
/// Ctrl-C, and clearing that on the way out would swallow the interrupt.
struct Feeder {
    handle: Option<JoinHandle<Result<()>>>,
    stop: Arc<AtomicBool>,
}

impl Feeder {
    fn spawn(
        source: Arc<Mutex<Box<dyn DsdSource>>>,
        producer: Producer<u8>,
        feed: Arc<FeedState>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = spawn_feeder(source, producer, feed, Arc::clone(&stop));
        Self {
            handle: Some(handle),
            stop,
        }
    }

    /// Stop reading and wait, returning what the reader ended with.
    fn join(&mut self) -> Result<()> {
        match self.handle.take() {
            Some(handle) => crate::player::stop_reader(&self.stop, handle),
            None => Ok(()),
        }
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        let _ = self.join();
    }
}

pub struct NativeSession {
    pauses: super::refill::Pauses,
    cancel: Arc<AtomicBool>,
    pub(crate) stream_id: u64,
    usb: super::device::ClaimDetails,
    pub(crate) sequence: Sequence,
    stream: NativeStream,
    /// Shared with the reader thread, which gives it up whenever a seek asks for it.
    source: Arc<Mutex<Box<dyn DsdSource>>>,
    feeder: Feeder,
    feed: Arc<FeedState>,
    state: Arc<PlaybackState>,
    buffer: ReaderBuffer,
    pub info: NativeInfo,
}

/// Ambiguity and missing identities both fail before USB re-enumeration.
pub(crate) fn find_dac(
    uid: &str,
    device_name: &str,
    format: Option<crate::dsd::DsdFormat>,
) -> Result<Dac> {
    let mut dacs = Dac::discover()?;
    if dacs.is_empty() {
        bail!("no unique compatible high-speed USB native DSD setting for the requested format");
    }
    let mut matches = dacs.iter().enumerate().filter(|(_, dac)| dac.matches(uid));
    let found = matches.next().map(|(index, _)| index);
    if matches.next().is_some() {
        bail!("multiple native DACs match {device_name}");
    }
    let Some(index) = found else {
        bail!(
            "Cannot verify a compatible native USB interface for {device_name}. Check the selected device, channel count and rate."
        );
    };
    // Duplicate serials/locations already failed above. Reacquisition
    // additionally matches the selected physical port and VID/PID.
    let mut selected = dacs.remove(index);
    if let Some(format) = format {
        selected.select(format).with_context(|| {
            format!(
                "{device_name} cannot play {} with {} channels natively",
                format.rate, format.channels
            )
        })?;
    }
    Ok(selected)
}

/// The DAC a track will play to: one the target is already holding, or one still to be
/// claimed. Only the second costs a race with `usbaudiod`.
enum Claim {
    Held(Held),
    Free(Dac),
}

impl Claim {
    fn name(&self) -> &str {
        match self {
            Self::Held(held) => &held.name,
            Self::Free(dac) => &dac.name,
        }
    }

    fn native(&self) -> NativeDsd {
        match self {
            Self::Held(held) => held.native,
            Self::Free(dac) => dac.native,
        }
    }

    /// The interfaces to stream on, taking them from `usbaudiod` if they are not held yet.
    fn hold(self, stop: &AtomicBool, dsd_rate: u32) -> Result<Held> {
        match self {
            Self::Held(held) => Ok(held),
            Self::Free(dac) => {
                let name = dac.name.clone();
                dac.acquire(stop, dsd_rate)
                    .with_context(|| format!("{name} cannot be claimed for native DSD"))
            }
        }
    }
}

impl NativeSession {
    /// Open the file, take the DAC away from `usbaudiod`, prefill, and start streaming.
    ///
    /// Reuse a claim retained for the same format. Playback hands it back
    /// before a change of rate or channel count, even between native streams.
    pub fn open(
        sequence: &Sequence,
        target: &mut Target,
        buffer_ms: Option<u32>,
        stop: &Arc<AtomicBool>,
        seconds: f64,
    ) -> Result<Self> {
        let plan = sequence.clone();
        let (source, initial_frame) = crate::player::prepare_reader(stop, move || {
            let opened = plan.source(32)?;
            let Some(mut source) = opened.into_dsd() else {
                bail!("source holds PCM, which has no native DSD path");
            };
            let dsd_rate = source.format().rate.hz();

            let initial_frame = if seconds > 0.0 {
                let slot = native::BYTES_PER_SUBSLOT as u64;
                let last_byte = source.total_bytes_per_channel().saturating_sub(1);
                let requested = seek_to(0.0, seconds, f64::from(dsd_rate) / 8.0, last_byte);
                source.seek(requested / slot * slot)? / slot
            } else {
                0
            };

            Ok((source, initial_frame))
        })?;
        let format = source.format();
        let channels = format.channels as usize;
        let dsd_rate = format.rate.hz();

        let frame_bytes = native::frame_bytes(channels);
        let frame_rate = format.rate.native_frame_rate();
        let buffer = ReaderBuffer::new(frame_rate, frame_bytes, buffer_ms);
        let bytes = buffer
            .frames
            .checked_mul(frame_bytes as u64)
            .filter(|&n| n <= 128 * 1024 * 1024)
            .context("native DSD buffer exceeds 128 MiB, check source rate and buffer duration")?;
        let (producer, consumer) = RingBuffer::<u8>::new(bytes as usize);

        let info = NativeInfo {
            name: target.name.clone(),
            format,
            frame_rate,
            samples: source.sample_count(),
        };

        let state = Arc::new(PlaybackState::default());
        let feed = Arc::new(FeedState {
            finished: Arc::clone(&state.eof),
            ..Default::default()
        });
        feed.frames_written.store(initial_frame, Ordering::Relaxed);
        let source = Arc::new(Mutex::new(source));
        // Anything below that returns early drops this, which stops and joins the reader.
        let feeder = Feeder::spawn(Arc::clone(&source), producer, Arc::clone(&feed));

        // Prefill before taking the device, so the first transfers carry music.
        crate::player::wait_prefill(stop, || {
            feed.frames_written.load(Ordering::Relaxed)
                >= initial_frame.saturating_add(buffer.startup)
                || feed.finished.load(Ordering::Relaxed)
                || feeder.handle.as_ref().is_some_and(JoinHandle::is_finished)
        })?;

        let mut feeder = feeder;
        if feeder.handle.as_ref().is_some_and(JoinHandle::is_finished)
            && feed.frames_written.load(Ordering::Relaxed) == initial_frame
        {
            feeder.join()?;
            bail!("reader stopped before native acquisition");
        }
        let claim = match target.dac.take() {
            Some(held) => Claim::Held(held),
            None => Claim::Free(find_dac(&target.uid, &target.name, Some(format))?),
        };
        // A file the DAC cannot carry puts the claim straight back, so the next track still
        // finds it held rather than paying for a fresh race.
        if let Err(error) = claim.native().accepts(format) {
            let name = claim.name().to_owned();
            if let Claim::Held(held) = claim {
                target.dac = Some(held);
            }
            return Err(error.context(name));
        }
        let name = claim.name().to_owned();

        let held = claim.hold(stop, dsd_rate)?;
        let usb = held.details;
        target.dac = Some(held);
        crate::player::check_cancelled(stop)?;
        state.frames_played.store(initial_frame, Ordering::Relaxed);
        state.splice.sent.store(initial_frame, Ordering::Release);
        let stream = NativeStream::start(
            &mut target.dac,
            consumer,
            channels,
            dsd_rate,
            Arc::clone(&state),
            stop,
        )
        .with_context(|| format!("{name} cannot play {} natively", format.rate))?;

        Ok(Self {
            pauses: Default::default(),
            stream_id: crate::player::next_stream_id(),
            usb,
            sequence: sequence.clone(),
            cancel: Arc::clone(stop),
            stream,
            source,
            feeder,
            feed,
            state,
            buffer,
            info,
        })
    }

    pub(crate) fn refill_sample(&self) -> super::refill::Sample {
        let ring = self.state.native_ring_frames.load(Ordering::Relaxed);
        self.feed.timing.sample(ring, self.pauses.sample(ring))
    }

    /// Hold the queue where it is. The engine keeps sending DSD silence, so the DAC stays
    /// locked and resuming costs no relock.
    pub fn set_paused(&self, paused: bool) {
        if self.is_paused() != paused {
            self.pauses.change(
                paused,
                self.state.native_ring_frames.load(Ordering::Relaxed),
            );
        }
        self.state.paused.store(paused, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.state.paused.load(Ordering::Relaxed)
    }

    pub(crate) fn committed_index(&self) -> usize {
        self.sequence
            .committed_index(self.state.splice.sent.load(Ordering::Acquire) * 32)
    }

    pub(crate) fn edit(
        &self,
        tracks: &[crate::reader::TrackRef],
        previous: &[Option<usize>],
        repeat: crate::engine::Repeat,
    ) -> Result<()> {
        let committed = self.state.splice.sent.load(Ordering::Acquire) * 32;
        let Some(end) = self
            .sequence
            .edit_after(tracks, previous, repeat, committed)?
        else {
            return Ok(());
        };
        self.state.splice.protect(end);
        self.feed.seeking.store(true, Ordering::Release);
        let sequence = self.sequence.clone();
        let state = Arc::clone(&self.state);
        let stop = Arc::clone(&self.cancel);
        let format = self.info.format;
        let at = crate::player::seek_reader(&self.cancel, &self.source, move |source| {
            let at = state.splice.trim(end, &stop)?;
            *source = sequence.native_suffix(at, format)?;
            Ok(at)
        })?;
        self.feed.frames_written.store(at, Ordering::Relaxed);
        self.feed.finished.store(false, Ordering::Relaxed);
        self.feed.seeking.store(false, Ordering::Release);
        Ok(())
    }

    /// Move to a position within the recording.
    ///
    /// The engine sends DSD silence throughout, so the DAC keeps lock across the jump and
    /// the seek costs it no relock.
    pub fn seek(&self, position: SeekPosition) -> Result<()> {
        self.state.seeking.store(true, Ordering::Relaxed);
        self.feed.seeking.store(true, Ordering::Relaxed);
        self.reposition(position)?;
        self.feed.seeking.store(false, Ordering::Relaxed);
        self.await_prefill();
        crate::player::check_cancelled(&self.cancel)?;
        self.state.seeking.store(false, Ordering::Relaxed);
        Ok(())
    }

    /// Take the source from the parked reader, move it, and drop the queue that was filled
    /// from the old position, moving the counters with it.
    fn reposition(&self, position: SeekPosition) -> Result<()> {
        let target = position.target(
            self.elapsed(),
            f64::from(self.info.format.rate.hz()) / 8.0,
            u64::MAX,
        );
        let slot = native::BYTES_PER_SUBSLOT as u64;
        let reached = crate::player::seek_reader(&self.cancel, &self.source, move |source| {
            source.seek(target / slot * slot)
        })?;
        self.state.drop_queued()?;
        let frames = reached / slot;
        self.state.frames_played.store(frames, Ordering::Relaxed);
        self.state.splice.sent.store(frames, Ordering::Release);
        self.feed.frames_written.store(frames, Ordering::Relaxed);
        self.feed.finished.store(false, Ordering::Relaxed);
        Ok(())
    }

    /// Let the reader get ahead again before the queue is served, so a seek does not land as
    /// an underrun. Bounded, because a seek to the end of the file never fills the queue.
    fn await_prefill(&self) {
        let deadline = Instant::now() + PREFILL_TIMEOUT;
        while self.progress().queued_frames < self.buffer.seek
            && !self.feed.finished.load(Ordering::Relaxed)
            && !self.cancel.load(Ordering::Acquire)
            && Instant::now() < deadline
        {
            thread::sleep(PARK);
        }
    }

    pub fn device(&self) -> DeviceInfo {
        DeviceInfo {
            stream_id: self.stream_id,
            output_channels: u32::from(self.usb.native.channels),
            storage_bits: 32,
            usb: Some(self.usb),
            name: self.info.name.clone(),
            carrier: "native DSD",
            bits: 32,
            pcm_rate: self.info.frame_rate,
            // Audio frames in flight per isochronous transfer.
            buffer_frames: self.info.frame_rate.div_ceil(250),
            transport: "integer",
            exclusive: true,
            mixing_disabled: true,
            volume: None,
        }
    }

    pub fn progress(&self) -> Progress {
        let frames_played = self.state.frames_played.load(Ordering::Relaxed);
        let written = self.feed.frames_written.load(Ordering::Relaxed);
        Progress {
            elapsed: self.elapsed(),
            frames_played,
            underrun_frames: self.underrun_frames(),
            queued_frames: written.saturating_sub(frames_played),
            queue_frames: self.buffer.frames,
        }
    }

    pub fn elapsed(&self) -> f64 {
        let played = self.state.frames_played.load(Ordering::Relaxed);
        (played.min(self.info.total_frames()) as f64 / f64::from(self.info.frame_rate))
            .min(self.info.samples as f64 / f64::from(self.info.format.rate.hz()))
    }

    pub fn underrun_frames(&self) -> u64 {
        self.state.underrun_frames.load(Ordering::Relaxed)
    }

    /// True once the whole file is queued and the engine has consumed all of it.
    pub fn is_complete(&self) -> bool {
        self.feed.finished.load(Ordering::Relaxed)
            && self.state.frames_played.load(Ordering::Relaxed)
                >= self.feed.frames_written.load(Ordering::Relaxed)
    }

    /// True when the engine gave up before the file was played out.
    ///
    /// A DAC that rejects a transfer ends the chain on the engine thread, which the session
    /// otherwise has no way of noticing: it would keep reporting a track that is playing
    /// nothing, and hold the DAC for as long as it did so.
    pub fn failure(&self) -> Option<String> {
        self.stream.failure().or_else(|| {
            (!self.stream.is_running()).then(|| "native USB engine exited unexpectedly".to_owned())
        })
    }

    pub fn reader_exited(&self) -> bool {
        self.feeder
            .handle
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
    }

    /// Play out the closing silence and stop the engine, handing the still-claimed DAC back
    /// to the caller. It comes back even when the reader ended in an error: a claim dropped
    /// on an error path costs the next track the same race as any other.
    pub fn finish(mut self) -> (Option<Held>, Result<()>) {
        self.state.silence.store(true, Ordering::Relaxed);
        thread::sleep(TAIL);
        let held = self.stream.stop();
        crate::diagnostics::end_episode(Some((self.underrun_frames(), self.refill_sample())));
        let result = self
            .feeder
            .join()
            .and_then(|()| match self.stream.failure() {
                Some(message) => Err(anyhow::anyhow!(message)),
                None => Ok(()),
            });
        (held, result)
    }
}

fn spawn_feeder(
    source: Arc<Mutex<Box<dyn DsdSource>>>,
    mut producer: Producer<u8>,
    feed: Arc<FeedState>,
    stop: Arc<AtomicBool>,
) -> JoinHandle<Result<()>> {
    thread::spawn(move || {
        let (channels, chunk_bytes) = {
            let source = source.lock().unwrap_or_else(PoisonError::into_inner);
            (source.format().channels as usize, source.chunk_bytes())
        };
        let mut planes: Vec<Box<[u8]>> = vec![vec![0; chunk_bytes].into(); channels];
        let mut packed = Vec::new();
        let result = feed_loop(
            &source,
            &mut producer,
            &feed,
            &stop,
            &mut planes,
            &mut packed,
        );
        feed.finished.store(true, Ordering::Relaxed);
        result
    })
}

/// Read, pack, and queue until the file ends or `stop` is set.
///
/// The source stays locked for as long as a chunk is in flight, so a seek that takes it back
/// knows nothing read from the old position is still on its way to the queue. Both waits give
/// it up as soon as a seek asks.
fn feed_loop(
    source: &Mutex<Box<dyn DsdSource>>,
    producer: &mut Producer<u8>,
    feed: &FeedState,
    stop: &AtomicBool,
    planes: &mut [Box<[u8]>],
    packed: &mut Vec<u8>,
) -> Result<()> {
    let frame_bytes = native::frame_bytes(planes.len());
    while !stop.load(Ordering::Relaxed) {
        let mut source = source.lock().unwrap_or_else(PoisonError::into_inner);
        // Recheck the seek flag after acquiring the repositioned source.
        if feed.seeking.load(Ordering::Acquire) {
            drop(source);
            feed.timing.queue_step(false);
            thread::sleep(PARK);
            continue;
        }
        feed.timing.begin_read();
        let read = source.read(planes);
        feed.timing.end_read();
        let count = read?;
        if count == 0 {
            // The end of the file, not the end of the thread: a seek back into the track
            // still has to find a reader.
            feed.finished.store(true, Ordering::Relaxed);
            drop(source);
            thread::sleep(PARK);
            continue;
        }
        packed.clear();
        let slices: Vec<&[u8]> = planes.iter().map(|plane| &plane[..count]).collect();
        native::pack_planes(&slices, packed);
        queue(producer, feed, stop, packed, frame_bytes)?;
    }
    Ok(())
}

/// Hand `packed` to the ring, waiting for room. A stop or a seek gives up on whatever is
/// left, which the queue it would have joined is dropping anyway.
fn queue(
    producer: &mut Producer<u8>,
    feed: &FeedState,
    stop: &AtomicBool,
    packed: &[u8],
    frame_bytes: usize,
) -> Result<()> {
    let mut offset = 0;
    while offset < packed.len() {
        if stop.load(Ordering::Relaxed) || feed.seeking.load(Ordering::Relaxed) {
            return Ok(());
        }
        let free = producer.slots() / frame_bytes * frame_bytes;
        if free == 0 {
            feed.timing.queue_step(false);
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        let take = free.min(packed.len() - offset);
        let chunk = producer.write_chunk_uninit(take)?;
        chunk.fill_from_iter(packed[offset..offset + take].iter().copied());
        feed.timing.queue_step(true);
        offset += take;
        feed.frames_written
            .fetch_add((take / frame_bytes) as u64, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::dsd::DsdRate;

    use super::*;
    #[test]
    fn native_edits_preserve_submitted_frames_and_both_channels() {
        use crate::engine::Repeat;
        let dir = crate::test_dir::tempdir().unwrap();
        // Include a join inside a carrier word. Keep the independent fixture
        // bits and reconstruct the expected interleaving without the packer.
        let bits = 3_200_003;
        let make =
            |name, seed| crate::sequence::tests::fixture(dir.path(), name, bits, 11_289_600, seed);
        let (a, left) = make("a.dsf", 1);
        let (b, right) = make("b.dsf", 2);
        let (c, middle) = make("c.dsf", 3);
        for pending in [0, 1411, 45158, 88200, 90316, 100001] {
            let late = 3528 + pending > bits / 32;
            let order = if late {
                [&left, &right, &middle]
            } else {
                [&left, &middle, &right]
            };
            let mut expected = Vec::new();
            for frame in 0..(3 * bits).div_ceil(32) {
                for (channel, _) in left.iter().enumerate() {
                    let mut word = 0_u32;
                    for at in frame * 32..frame * 32 + 32 {
                        let bit = if at < 3 * bits {
                            order[at / bits][channel][at % bits]
                        } else {
                            (crate::dsd::DSD_SILENCE_BYTE >> (7 - at % 8)) & 1
                        };
                        word = (word << 1) | u32::from(bit);
                    }
                    expected.extend(word.to_be_bytes());
                }
            }
            let plan = Sequence::new(&[a.clone(), b.clone()], 0, Repeat::Off);
            let source = Arc::new(Mutex::new(plan.source(32).unwrap().into_dsd().unwrap()));
            let state = Arc::new(PlaybackState::default());
            let feed = Arc::new(FeedState {
                finished: state.eof.clone(),
                ..Default::default()
            });
            let buffer = ReaderBuffer::new(352_800, 8, None);
            let (tx, rx) = RingBuffer::new(buffer.frames as usize * 8);
            let feeder = Feeder::spawn(source.clone(), tx, feed.clone());
            let until = Instant::now() + Duration::from_secs(5);
            while !feed.finished.load(Ordering::Relaxed) {
                assert!(Instant::now() < until);
                thread::sleep(PARK);
            }
            let p = crate::player::Playback::Native(Box::new(NativeSession {
                pauses: Default::default(),
                cancel: Default::default(),
                stream_id: 1,
                usb: crate::output::usb::device::ClaimDetails {
                    vendor: 0,
                    product: 0,
                    native: NativeDsd {
                        control_interface: 0,
                        streaming_interface: 1,
                        alt_setting: 4,
                        clock_id: 5,
                        clock_validity: true,
                        out_endpoint: 1,
                        feedback_endpoint: None,
                        max_packet: 776,
                        channels: 2,
                    },
                    attempts: 1,
                    polls: 1,
                    elapsed: Duration::ZERO,
                },
                sequence: plan,
                stream: crate::output::usb::stream::offline_stream(),
                source,
                feeder,
                feed,
                state: state.clone(),
                buffer,
                info: NativeInfo {
                    name: "offline".into(),
                    format: DsdFormat {
                        channels: 2,
                        rate: crate::dsd::DsdRate::new(11_289_600),
                    },
                    frame_rate: 352_800,
                    samples: bits as u64,
                },
            }));

            let (send, recv) = std::sync::mpsc::channel();
            let total = expected.len();
            let output = state.clone();
            let consumer = thread::spawn(move || {
                crate::output::usb::stream::render_edit(rx, output, send, pending, total)
            });
            recv.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(p.index(), 0);
            assert_eq!(p.insertion_index(), usize::from(late));
            if late {
                p.edit(
                    &[a.clone(), b.clone(), c.clone()],
                    &[Some(0), Some(1), None],
                    Repeat::Off,
                )
                .unwrap();
            } else {
                p.edit(
                    &[a.clone(), c.clone(), b.clone()],
                    &[Some(0), None, Some(1)],
                    Repeat::Off,
                )
                .unwrap();
            }
            while !state.eof.load(Ordering::Acquire) {
                assert!(Instant::now() < until);
                thread::sleep(PARK);
            }
            p.set_paused(false);
            let actual = consumer.join().unwrap();
            assert_eq!(
                actual.iter().zip(&expected).position(|(x, y)| x != y),
                None,
                "pending {pending}"
            );
            assert_eq!(p.snapshot().1.underrun_frames, 0);
        }
    }

    #[test]
    fn short_native_buffers_can_prefill_the_entire_usb_window() {
        use super::{ReaderBuffer, TAIL, minimum_prefill};
        use crate::output::usb::stream::WINDOW_MS;
        for rate in [88_200, 176_400, 352_800, 705_600] {
            let minimum = minimum_prefill(rate);
            assert!(minimum > (u64::from(rate) * WINDOW_MS).div_ceil(1000));
            assert!(ReaderBuffer::new(rate, 8, Some(20)).frames >= minimum);
            let old = ReaderBuffer::new(rate, 8, Some(500));
            let default = ReaderBuffer::new(rate, 8, None);
            assert_eq!(old.frames, u64::from(rate) / 2);
            assert_eq!(default.frames, 3 * old.frames);
            assert_eq!((default.startup, default.seek), (old.startup, old.seek));
            assert_eq!((default.startup, default.seek), (minimum, minimum));
            let custom = ReaderBuffer::new(rate, 8, Some(2000));
            assert_eq!(custom.startup, u64::from(rate));
            assert_eq!(custom.seek, u64::from(rate) / 2);
        }
        assert!(TAIL.as_millis() > u128::from(WINDOW_MS));
    }

    fn info(bytes_per_channel: u64) -> NativeInfo {
        NativeInfo {
            name: "Cayin RU7".to_owned(),
            format: DsdFormat {
                rate: DsdRate::new(11_289_600),
                channels: 2,
            },
            frame_rate: 352_800,
            samples: bytes_per_channel * 8,
        }
    }

    #[test]
    fn a_file_that_is_not_a_whole_number_of_frames_keeps_every_byte_it_has() {
        // One byte short of 101 frames: the final byte group still needs a slot.
        let info = info(403);

        assert_eq!(info.total_frames(), 101);
        assert_eq!(info.samples, 403 * 8);
    }

    #[test]
    fn dropping_a_prefilled_native_feeder_releases_its_reader_when_the_ring_is_full() {
        use super::*;
        let dir = crate::test_dir::tempdir().unwrap();
        let (track, _) =
            crate::sequence::tests::fixture(dir.path(), "blocked.dsf", 65_536, 11_289_600, 1);
        let plan = Sequence::new(&[track], 0, crate::engine::Repeat::Off);
        let source = Arc::new(Mutex::new(plan.source(32).unwrap().into_dsd().unwrap()));
        let weak = Arc::downgrade(&source);
        let (tx, rx) = RingBuffer::new(16);
        let feed = Arc::new(FeedState::default());
        let feeder = Feeder::spawn(source, tx, Arc::clone(&feed));
        let deadline = Instant::now() + Duration::from_secs(2);
        while rx.slots() < 16 && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(rx.slots(), 16);
        drop(feeder); // also the early acquisition failure path
        assert!(weak.upgrade().is_none());
        assert!(feed.finished.load(Ordering::Relaxed));
    }

    #[test]
    fn a_whole_number_of_frames_reports_four_bytes_each() {
        let info = info(404);

        assert_eq!(info.total_frames(), 101);
        assert_eq!(info.samples, 404 * 8);
    }
}
