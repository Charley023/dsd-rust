use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::AudioFormat;
use crate::diagnostics::handover::record;
use crate::dsd::DsdRate;
use crate::engine::Repeat;
use crate::output::hal::Volume;
use crate::output::stream::{
    Carrier, DOP_PCM_RATES, DeviceBusy, Output, Request, dop_layouts, probe_dop_rate,
};
use crate::output::usb::device::Held;
use crate::output::usb::session::NativeSession;
use crate::output::{self, hal::Device};
use crate::reader::tags::TrackTags;
use crate::reader::{self, Source, TrackRef};
use crate::sequence::{Segment, Sequence};
use anyhow::{Context, Result, bail};
use rtrb::{Producer, RingBuffer};
use tracing::{debug, warn};

/// How long the DAC keeps receiving silence after the music ends, so it does not pop.
const TAIL: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_millis(20);
/// A track gets this many goes at claiming a device that is still switching rate.
const SETUP_ATTEMPTS: u32 = 4;
const SETTLE: Duration = Duration::from_millis(300);
/// Minimum interval from output release to setup for a different format.
/// This is a settling policy, not a measurement of decoder lock.
const FORMAT_CHANGE_GAP: Duration = Duration::from_secs(1);
/// Bound the extra wait after an interrupted exclusive Core Audio session.
const MAX_RESTART_WAIT: Duration = Duration::from_secs(1);
/// How long to wait for a DAC to reappear in Core Audio after a native claim is released.
const REATTACH_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a seek gives the reader to get ahead again before the queue is served.
pub(crate) const PREFILL_TIMEOUT: Duration = Duration::from_millis(300);
/// How long a parked reader sleeps between looking at why it was parked.
pub(crate) const PARK: Duration = Duration::from_millis(5);

#[derive(Debug, thiserror::Error)]
#[error("playback cancelled")]
pub(crate) struct PlaybackCancelled;

pub(crate) fn check_cancelled(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        return Err(PlaybackCancelled.into());
    }
    Ok(())
}

/// A file open or decoder seek may be blocked in the OS. Only the reader goes
/// onto this thread, so cancellation never leaves a device on a blocked thread.
pub(crate) fn prepare_reader<T: Send + 'static>(
    stop: &AtomicBool,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};
    check_cancelled(stop)?;
    let (send, receive) = sync_channel(1);
    thread::Builder::new()
        .name("dsd-reader-open".into())
        .spawn(move || {
            let _ = send.send(work());
        })?;
    loop {
        check_cancelled(stop)?;
        match receive.recv_timeout(PARK) {
            Ok(result) => {
                check_cancelled(stop)?;
                return result;
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => bail!("audio reader panicked during setup"),
        }
    }
}

/// A feeder can hold this lock inside a filesystem read. Keep both lock
/// acquisition and the decoder seek off the DAC owner's thread. The feeder
/// stays parked until the owner has also flushed the previous audio.
pub(crate) fn seek_reader<T: Send + 'static>(
    stop: &Arc<AtomicBool>,
    source: &Arc<Mutex<T>>,
    work: impl FnOnce(&mut T) -> Result<u64> + Send + 'static,
) -> Result<u64> {
    let source = Arc::clone(source);
    let token = Arc::clone(stop);
    prepare_reader(stop, move || {
        let mut source = source.lock().unwrap_or_else(PoisonError::into_inner);
        check_cancelled(&token)?;
        work(&mut *source)
    })
}

/// Wait for the ring or its producer without blocking Stop and Quit.
pub(crate) fn wait_prefill(stop: &AtomicBool, mut ready: impl FnMut() -> bool) -> Result<()> {
    loop {
        check_cancelled(stop)?;
        if ready() {
            return Ok(());
        }
        thread::sleep(PARK);
    }
}

pub(crate) fn stop_reader(stop: &AtomicBool, handle: thread::JoinHandle<Result<()>>) -> Result<()> {
    stop.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_millis(200);
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            // The producer and file remain owned by this reader until its OS read returns.
            return Ok(());
        }
        thread::sleep(PARK);
    }
    handle
        .join()
        .map_err(|_| anyhow::anyhow!("audio reader panicked"))?
}

/// Keep the initiating error as well as any error returning the DAC to macOS.
pub(crate) fn with_handback<T>(result: Result<T>, release: Result<()>) -> Result<T> {
    match (result, release) {
        (Err(error), Err(handback)) => {
            // The watchdog and the session join can both report the same USB
            // failure. Keep any additional release error and its concrete type.
            let message = format!("{error:#}");
            if handback.to_string() == message {
                Err(handback)
            } else {
                Err(handback.context(message))
            }
        }
        (_, Err(error)) | (Err(error), _) => Err(error),
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// Where `delta` seconds from `elapsed` lands, in whatever unit `per_second` counts, clamped
/// to `total`. Carrier frames for a Core Audio session, DSD bytes for a native one.
pub(crate) fn seek_to(elapsed: f64, delta: f64, per_second: f64, total: u64) -> u64 {
    let seconds = (elapsed + delta).max(0.0);
    let unit = ((seconds * per_second) as u64).min(total);
    // A saved position (unit / rate) can multiply back to just below the
    // same integer. Correct only an exact round trip, never a nearby seek.
    if unit < total && (unit + 1) as f64 / per_second == seconds {
        unit + 1
    } else {
        unit
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SeekPosition {
    Relative(f64),
    Absolute(f64),
}

impl SeekPosition {
    pub(crate) fn target(self, elapsed: f64, per_second: f64, total: u64) -> u64 {
        match self {
            Self::Relative(delta) => seek_to(elapsed, delta, per_second, total),
            Self::Absolute(seconds) => seek_to(0.0, seconds, per_second, total),
        }
    }
}

/// The requested policy. The actual transport is published by the open session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DsdMode {
    #[default]
    Automatic,
    DopOnly,
    NativeOnly,
}

pub struct PlayOptions {
    pub dsd_mode: DsdMode,
    pub exclusive: bool,
    /// An explicit CLI override. Otherwise use the selected transport's default.
    pub buffer_ms: Option<u32>,
    pub buffer_frames: Option<u32>,
}

/// HAL properties can look restored before a slow device can start again.
/// Use the previous start time as a bounded estimate, never as proof of lock.
#[derive(Clone, Copy)]
struct Restart {
    released: Instant,
    startup: Duration,
    original_rate: f64,
}

impl Restart {
    fn ready(self, elapsed: Duration, restored: impl FnOnce(f64) -> bool) -> bool {
        elapsed >= MAX_RESTART_WAIT
            || (elapsed >= self.startup.saturating_mul(2) && restored(self.original_rate))
    }
}

fn sleep_until_or_cancel(stop: &AtomicBool, deadline: Instant) -> Result<()> {
    loop {
        check_cancelled(stop)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        thread::sleep(remaining.min(PARK));
    }
}

/// An explicit Stop or queue replacement can precede opening the next file.
/// A retained native claim updates this timestamp when actually handed back.
#[derive(Clone, Copy)]
struct PreviousOutput {
    native: bool,
    format: AudioFormat,
    released: Instant,
}

/// The device a playlist plays to, resolved once: holding a device exclusively moves the
/// system default elsewhere, so re-resolving between tracks would pick the wrong one.
pub struct Target {
    pub device: Device,
    pub(crate) uid: String,
    pub name: String,
    /// Read once, because `device` goes stale while the DAC is held natively and the rates
    /// are a property of the DAC rather than of the `AudioDeviceID` it happens to have.
    dop_rates: Vec<(u32, u32)>,
    /// DoP carrier rates the DAC's own clock claims that Core Audio does not advertise,
    /// waiting to be probed. A rate leaves this list the first time it is tried, so one the
    /// device turns down does not cost a probe again on every track.
    unprobed_rates: Option<Vec<u32>>,
    /// Unadvertised rates a probe proved the device accepts, which the stream choice has to
    /// be told about because they are in no format list it can read.
    probed_rates: Vec<(u32, u16)>,
    /// Keep the USB claim for compatible native starts only. Each handback
    /// re-enumerates the device and requires racing usbaudiod on the next claim.
    pub dac: Option<Held>,
    /// Set once the native path has been taken, because claiming a DAC re-enumerates it and
    /// that retires the `AudioDeviceID` `device` names.
    stale: bool,
    /// QUEUE can release the old stream in a separate command before START.
    restart: Option<Restart>,
    previous_output: Option<PreviousOutput>,
}

impl Target {
    pub fn resolve(query: Option<&str>) -> Result<Self> {
        let (device, name) = output::find_device(query)?;
        let dop_rates = dop_layouts(&device);
        Ok(Self {
            unprobed_rates: None,
            probed_rates: Vec::new(),
            dop_rates,
            uid: device.uid()?,
            device,
            name,
            dac: None,
            stale: false,
            restart: None,
            previous_output: None,
        })
    }

    /// Run before any rate probe or acquisition on either transport. The same
    /// decoded format comparison also controls gapless joins in Sequence.
    fn prepare_format(
        &mut self,
        next: AudioFormat,
        mode: DsdMode,
        stop: &AtomicBool,
    ) -> Result<()> {
        let Some(previous) = self.previous_output else {
            return Ok(());
        };
        // Even at the same DSD rate, a policy change can move between
        // Core Audio and USB. Wait before a possible clock-changing probe.
        if previous.format == next {
            let Some(dsd) = next.dsd() else { return Ok(()) };
            let same_route = match mode {
                DsdMode::NativeOnly => previous.native,
                DsdMode::DopOnly => !previous.native,
                DsdMode::Automatic => {
                    let rate = dsd.rate.dop_pcm_rate();
                    if self.known_dop(rate, dsd.channels) {
                        !previous.native
                    } else {
                        previous.native
                            && self
                                .unprobed_rates
                                .as_ref()
                                .is_some_and(|rates| !rates.contains(&rate))
                    }
                }
            };
            if same_route {
                return Ok(());
            }
        }

        // Native-to-native rate changes also start from a fully released DAC.
        self.release_dac()?;
        let released = self
            .previous_output
            .context("Missing release timestamp after DAC handback")?
            .released;
        record(format_args!(
            "format_change_wait from={:?} to={:?} elapsed_us={} minimum_us={} previous_native={} mode={mode:?}",
            previous.format,
            next,
            released.elapsed().as_micros(),
            FORMAT_CHANGE_GAP.as_micros(),
            previous.native
        ));
        let result = sleep_until_or_cancel(stop, released + FORMAT_CHANGE_GAP);
        record(format_args!(
            "format_change_wait_end elapsed_us={} cancelled={}",
            released.elapsed().as_micros(),
            result.is_err()
        ));
        result?;
        // The full gap covers the interrupted Core Audio restart budget too.
        self.restart = None;
        Ok(())
    }

    fn wait_for_restart(&mut self, stop: &AtomicBool) -> Result<()> {
        if let Some(previous) = self.restart {
            record(format_args!(
                "restart_wait elapsed_us={} prior_start_us={} restore_hz={}",
                previous.released.elapsed().as_micros(),
                previous.startup.as_micros(),
                previous.original_rate
            ));
            loop {
                check_cancelled(stop)?;
                if previous.ready(previous.released.elapsed(), |rate| {
                    self.device.hog_owner().is_none()
                        && self
                            .device
                            .nominal_sample_rate()
                            .is_ok_and(|actual| (actual - rate).abs() < 0.5)
                }) {
                    break;
                }
                thread::sleep(PARK);
            }
            record(format_args!(
                "restart_wait_end elapsed_us={}",
                previous.released.elapsed().as_micros()
            ));
            self.restart = None;
        }
        Ok(())
    }

    fn requires_native(
        &mut self,
        format: AudioFormat,
        mode: DsdMode,
        stop: &AtomicBool,
    ) -> Result<bool> {
        let Some(dsd) = format.dsd() else {
            return Ok(false);
        };
        // A DoP probe can change the Core Audio clock or release a retained
        // native claim. Skip the probe entirely when USB is required.
        if mode == DsdMode::NativeOnly {
            return Ok(true);
        }
        if self.carries_dop(dsd.rate, dsd.channels, stop)? {
            return Ok(false);
        }
        anyhow::ensure!(
            mode != DsdMode::DopOnly,
            "{} cannot carry {format} over DoP. Choose another output or change DSD mode after stopping.",
            self.name
        );
        Ok(true)
    }

    fn known_dop(&self, rate: u32, channels: u16) -> bool {
        self.dop_rates
            .iter()
            .any(|&(hz, n)| hz == rate && n >= u32::from(channels))
            || self.probed_rates.contains(&(rate, channels))
    }

    /// Carrier capacity alone cannot confirm that a DAC decodes DoP.
    ///
    /// A rate Core Audio does not advertise is not one the DAC has refused: the advertised
    /// list is an intersection that is sometimes narrower than the hardware. Where the DAC's
    /// clock claims the rate regardless, setting it and reading it back settles the question,
    /// and a DAC that answers yes skips the native path and the interface race behind it.
    fn carries_dop(&mut self, rate: DsdRate, channels: u16, stop: &AtomicBool) -> Result<bool> {
        let pcm_rate = rate.dop_pcm_rate();
        if self.known_dop(pcm_rate, channels) {
            return Ok(true);
        }
        check_cancelled(stop)?;
        let unprobed = self
            .unprobed_rates
            .get_or_insert_with(|| unadvertised_dop_rates(&self.uid, &self.name, &self.dop_rates));
        check_cancelled(stop)?;
        if !unprobed.contains(&pcm_rate) {
            return Ok(false);
        }

        // The probe goes through Core Audio, which cannot see a DAC this process is holding
        // for native DSD, so a claim carried over from an earlier track ends before it.
        self.restore_core_audio(stop)?;
        if self.device.hog_owner().is_some() {
            bail!(
                "{} is in exclusive use. Close the other player before probing DoP",
                self.name
            );
        }
        let accepted = probe_dop_rate(&self.device, pcm_rate, channels, stop)?;
        check_cancelled(stop)?;
        if let Some(rates) = &mut self.unprobed_rates {
            rates.retain(|r| *r != pcm_rate);
        }
        if !accepted {
            return Ok(false);
        }
        debug!(
            "{}: takes an unadvertised {pcm_rate} Hz DoP carrier",
            self.name
        );
        self.probed_rates.push((pcm_rate, channels));
        Ok(true)
    }

    /// Where the device's own volume control sits, when macOS can see it and it has one.
    ///
    /// A DAC held for native DSD has left Core Audio, and one that attenuates nowhere but in
    /// its own analogue stage has no control to read.
    pub fn volume(&self) -> Option<Volume> {
        if self.stale {
            return None;
        }
        self.device.volume()
    }

    /// Move the device's volume by `decibels`.
    pub fn adjust_volume(&self, decibels: f32) -> Result<Volume> {
        if self.stale {
            bail!(
                "{} is claimed for native DSD, so macOS has no volume control over it",
                self.name
            );
        }
        self.device
            .adjust_volume(decibels)
            .with_context(|| format!("{} volume", self.name))
    }

    /// Hand a natively held DAC back to `usbaudiod`. Instant, because picking the device up
    /// again is left to whoever next needs it through Core Audio.
    pub fn release_dac(&mut self) -> Result<()> {
        let Some(held) = self.dac.take() else {
            return Ok(());
        };
        record(format_args!(
            "usb_handback_begin prior_device={} vid={:04x} pid={:04x}",
            self.device.0, held.details.vendor, held.details.product
        ));
        let result = held.release();
        if let Some(previous) = &mut self.previous_output {
            previous.released = Instant::now();
        }
        record(format_args!("usb_handback_end ok={}", result.is_ok()));
        result
    }

    /// Hand back any native claim and point `device` at the DAC again, ready for Core Audio.
    ///
    /// Core Audio cannot see a device whose interfaces this process holds, and claiming one
    /// re-enumerates it, which retires the `AudioDeviceID` that `device` names. The device is
    /// looked up by its original UID because enumeration can change both its ID and the system default.
    fn restore_core_audio(&mut self, stop: &AtomicBool) -> Result<()> {
        self.release_dac()?;
        check_cancelled(stop)?;
        if !self.stale && self.device.uid().is_ok_and(|uid| uid == self.uid) {
            return Ok(());
        }
        let name = self.name.clone();
        record(format_args!(
            "hal_lookup_begin prior_device={}",
            self.device.0
        ));
        let mut polls = 0;
        let deadline = Instant::now() + REATTACH_TIMEOUT;
        loop {
            check_cancelled(stop)?;
            // A device on its way out is still listed for a moment, but its streams are
            // already gone, so the rates it reports are what says it is really back.
            polls += 1;
            if let Ok((device, found)) = output::find_device(Some(&self.uid))
                && device.uid().is_ok_and(|uid| uid == self.uid)
                && device.output_streams().is_ok_and(|s| !s.is_empty())
            {
                record(format_args!(
                    "hal_rediscovered device={} polls={polls} uid_match=true",
                    device.0
                ));
                self.device = device;
                self.name = found;
                self.stale = false;
                return Ok(());
            }
            if Instant::now() >= deadline {
                record(format_args!("hal_lookup_timeout polls={polls}"));
                bail!("{name} has not come back to Core Audio since it was handed back");
            }
            thread::sleep(SETTLE);
        }
    }
}

/// DoP carrier rates the DAC's clock reports that Core Audio does not advertise.
///
/// `kAudioStreamPropertyAvailablePhysicalFormats` is derived from the intersection of the
/// streaming alternate settings with the clock ranges, and a DAC that lists no PCM alternate
/// setting at a rate its clock reaches drops out of that intersection. The clock's own RANGE
/// report is the second opinion, and the only rates worth the cost of a probe are the ones
/// the two disagree on.
fn unadvertised_dop_rates(uid: &str, name: &str, advertised: &[(u32, u32)]) -> Vec<u32> {
    let Ok(dac) = output::usb::session::find_dac(uid, name, None) else {
        return Vec::new();
    };
    let clock = match dac.clock_rates() {
        Ok(clock) => clock,
        Err(error) => {
            debug!("{name}: cannot read the clock range, so no rate is probed: {error}");
            return Vec::new();
        }
    };
    let mut rates = Vec::new();
    for rate in DOP_PCM_RATES {
        if clock.contains(&rate) && !advertised.iter().any(|&(hz, _)| hz == rate) {
            rates.push(rate);
        }
    }
    rates
}

#[derive(Debug, Default)]
struct FeedState {
    frames_written: AtomicU64,
    finished: Arc<AtomicBool>,
    /// Set to park the reader, so a seek can take the source and drop the queue knowing
    /// nothing from the old position is still on its way.
    seeking: AtomicBool,
}

/// What the recording being played contains.
#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub container: &'static str,
    pub tags: TrackTags,
    pub format: AudioFormat,
    pub duration: f64,
    /// Carrier frames the whole recording holds.
    pub total_frames: u64,
}

/// Correlate status snapshots without consulting the audio callback.
pub(crate) fn next_stream_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What the device settled on for this track.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub stream_id: u64,
    pub output_channels: u32,
    pub storage_bits: usize,
    pub usb: Option<crate::output::usb::device::ClaimDetails>,
    pub name: String,
    /// How the audio reaches the DAC: "DoP", "native DSD", or "PCM".
    pub carrier: &'static str,
    /// Width of one sample as the carrier presents it.
    pub bits: u32,
    pub pcm_rate: u32,
    pub buffer_frames: u32,
    pub transport: &'static str,
    pub exclusive: bool,
    pub mixing_disabled: bool,
    pub volume: Option<f32>,
}

/// A snapshot of a running session, cheap enough to take on every UI frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Progress {
    pub elapsed: f64,
    pub frames_played: u64,
    pub underrun_frames: u64,
    pub queued_frames: u64,
    pub queue_frames: u64,
}

impl Progress {
    pub fn queue_fill(&self) -> f64 {
        if self.queue_frames == 0 {
            return 0.0;
        }
        self.queued_frames as f64 / self.queue_frames as f64
    }
}

/// One track playing to one device: the reader thread, the carrier queue, and the callback.
pub struct Session {
    cancel: Arc<AtomicBool>,
    startup: Duration,
    sequence: Sequence,
    heartbeat: std::cell::Cell<(u64, Instant)>,
    output: Output,
    /// Shared with the reader thread, which gives it up whenever a seek asks for it.
    source: Arc<Mutex<Source>>,
    feeder: Option<thread::JoinHandle<Result<()>>>,
    feed: Arc<FeedState>,
    stop: Arc<AtomicBool>,
    queue_frames: u64,
    pub track: TrackInfo,
    pub device: DeviceInfo,
}

impl Session {
    /// Open the recording, take over the device, prefill the queue, and start the callback.
    pub fn open(
        sequence: &Sequence,
        target: &Target,
        options: &PlayOptions,
        stop: &Arc<AtomicBool>,
        seconds: f64,
    ) -> Result<Self> {
        let plan = sequence.clone();
        let (source, initial_frame) = prepare_reader(stop, move || {
            let mut source = plan.source(16)?;
            let initial_frame = if seconds > 0.0 {
                let requested = seek_to(
                    0.0,
                    seconds,
                    f64::from(source.format().carrier_rate()),
                    source.total_frames().saturating_sub(1),
                );
                source.seek(requested)?
            } else {
                0
            };

            Ok((source, initial_frame))
        })?;
        let format = source.format();
        let channels = format.channels() as usize;
        let pcm_rate = format.carrier_rate();
        let info = TrackInfo {
            container: source.container(),
            tags: source.tags().clone(),
            format,
            duration: source.duration_secs(),
            total_frames: source.total_frames(),
        };

        let device = target.device;
        // Room for the queue the reader fills, and never less than a few of its chunks: a
        // chunk that cannot fit would leave the reader waiting for room that never comes.
        let capacity = (pcm_rate as usize * channels * options.buffer_ms.unwrap_or(500) as usize
            / 1000)
            .max(1 << 14)
            .max(source.chunk_frames() * channels * 4);
        let (producer, consumer) = RingBuffer::<i32>::new(capacity);

        let request = Request {
            pcm_rate,
            channels: format.channels(),
            carrier: match format {
                AudioFormat::Dsd(_) => Carrier::Dop,
                AudioFormat::Pcm(_) => Carrier::Pcm,
            },
            exclusive: options.exclusive,
            buffer_frames: options.buffer_frames,
            allow_unadvertised_rate: target.probed_rates.contains(&(pcm_rate, format.channels())),
        };
        let mut output = Output::open(device, &request, consumer, stop)
            .with_context(|| format!("{} cannot play {format}", target.name))?;

        let device = DeviceInfo {
            stream_id: next_stream_id(),
            output_channels: output.stream_channels(),
            storage_bits: output.encoding.bytes_per_sample() * 8,
            usb: None,
            name: target.name.clone(),
            carrier: format.carrier_name(),
            bits: format.carrier_bits(),
            pcm_rate,
            buffer_frames: output.buffer_frames,
            transport: if output.encoding.is_integer() {
                "integer"
            } else {
                "float32"
            },
            exclusive: output.is_exclusive(),
            mixing_disabled: output.mixing_disabled(),
            volume: (!output.encoding.is_integer())
                .then(|| target.device.volume_scalar())
                .flatten(),
        };

        let feed = Arc::new(FeedState {
            finished: Arc::clone(&output.state.eof),
            ..Default::default()
        });
        feed.frames_written.store(initial_frame, Ordering::Relaxed);
        output
            .state
            .frames_played
            .store(initial_frame, Ordering::Relaxed);
        let source = Arc::new(Mutex::new(source));
        let feeder_stop = Arc::new(AtomicBool::new(false));
        let feeder = spawn_feeder(
            Arc::clone(&source),
            producer,
            Arc::clone(&feed),
            Arc::clone(&feeder_stop),
        );

        let prefill = (capacity / channels / 2) as u64;
        let ready = wait_prefill(stop, || {
            feed.frames_written.load(Ordering::Relaxed) >= initial_frame.saturating_add(prefill)
                || feed.finished.load(Ordering::Relaxed)
                || feeder.is_finished()
        });
        if ready.is_err()
            || (feeder.is_finished()
                && feed.frames_written.load(Ordering::Relaxed) == initial_frame)
        {
            let stopped = stop_reader(&feeder_stop, feeder);
            let failure = ready
                .and(stopped)
                .and_then(|()| bail!("audio reader stopped before Core Audio started"));
            return with_handback(failure, output.close());
        }
        record(format_args!(
            "prefill_complete stream_id={} queued_frames={}",
            device.stream_id,
            feed.frames_written
                .load(Ordering::Relaxed)
                .saturating_sub(initial_frame)
        ));
        let starting = Instant::now();
        if let Err(error) = output.start(stop) {
            let failure = with_handback(Err(error), stop_reader(&feeder_stop, feeder));
            return with_handback(failure, output.close());
        }
        Ok(Self {
            startup: starting.elapsed(),
            sequence: sequence.clone(),
            cancel: Arc::clone(stop),
            heartbeat: std::cell::Cell::new((0, Instant::now())),
            output,
            source,
            feeder: Some(feeder),
            feed,
            stop: feeder_stop,
            queue_frames: (capacity / channels) as u64,
            track: info,
            device,
        })
    }

    /// Open a track, giving a device that is still settling from the previous one more goes.
    pub fn open_retrying(
        sequence: &Sequence,
        target: &Target,
        options: &PlayOptions,
        stop: &Arc<AtomicBool>,
        seconds: f64,
    ) -> Result<Self> {
        let mut last = None;
        for attempt in 1..=SETUP_ATTEMPTS {
            record(format_args!(
                "hal_setup attempt={attempt} device={}",
                target.device.0
            ));
            let error = match Self::open(sequence, target, options, stop, seconds) {
                Ok(session) => return Ok(session),
                Err(error) => error,
            };
            record(format_args!(
                "hal_setup_failed attempt={attempt} cancelled={} cleanup_failed={}",
                error.is::<PlaybackCancelled>(),
                error.is::<crate::output::stream::CleanupFailure>()
            ));
            let Some(busy) = error.downcast_ref::<DeviceBusy>() else {
                return Err(error);
            };
            // A single synchronous call already consumed the full budget.
            // Short refusals can still recover via the existing setup retries.
            if options.exclusive && busy.blocked_for_start_timeout() {
                bail!(
                    "The selected output failed to start (AudioDeviceStart status 35 after {:.2} s). Wait a moment and press Play again.",
                    busy.start_call.as_secs_f64()
                );
            }
            if attempt == SETUP_ATTEMPTS {
                return Err(error);
            }
            debug!("{error}; retrying Core Audio acquisition");
            sleep_until_or_cancel(stop, Instant::now() + SETTLE)?;
            last = Some(error);
        }
        Err(last.expect("the loop runs at least once"))
    }

    pub fn progress(&self) -> Progress {
        let frames_played = self.output.state.frames_played.load(Ordering::Relaxed);
        let written = self.feed.frames_written.load(Ordering::Relaxed);
        Progress {
            elapsed: (frames_played.min(self.track.total_frames) as f64
                / f64::from(self.device.pcm_rate))
            .min(self.track.duration),
            frames_played,
            underrun_frames: self.output.state.underrun_frames.load(Ordering::Relaxed),
            queued_frames: written.saturating_sub(frames_played),
            queue_frames: self.queue_frames,
        }
    }

    /// True once the whole recording has been queued and the callback has consumed all of it.
    pub fn is_complete(&self) -> bool {
        self.feed.finished.load(Ordering::Relaxed)
            && self.output.state.frames_played.load(Ordering::Relaxed)
                >= self.feed.frames_written.load(Ordering::Relaxed)
    }

    /// Hold the queue where it is. The callback keeps sending carrier silence, so a DSD
    /// stream keeps its lock and resuming does not cost the DAC a relock.
    pub fn set_paused(&self, paused: bool) {
        self.output.state.paused.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.output.state.paused.load(Ordering::Relaxed)
    }

    /// Move to a position within the recording.
    ///
    /// The callback sends silence throughout, so the DAC keeps lock across the jump and the
    /// seek costs it no relock.
    pub fn seek(&self, position: SeekPosition) -> Result<()> {
        self.output.state.seeking.store(true, Ordering::Relaxed);
        self.feed.seeking.store(true, Ordering::Relaxed);
        self.reposition(position)?;
        self.feed.seeking.store(false, Ordering::Relaxed);
        self.await_prefill();
        crate::player::check_cancelled(&self.cancel)?;
        self.output.state.seeking.store(false, Ordering::Relaxed);
        Ok(())
    }

    /// Take the source from the parked reader, move it, and drop the queue that was filled
    /// from the old position, moving the counters with it.
    fn reposition(&self, position: SeekPosition) -> Result<()> {
        let target = position.target(
            self.progress().elapsed,
            f64::from(self.device.pcm_rate),
            u64::MAX,
        );
        let frames = crate::player::seek_reader(&self.cancel, &self.source, move |source| {
            source.seek(target)
        })?;
        self.output.state.drop_queued()?;
        self.output
            .state
            .frames_played
            .store(frames, Ordering::Relaxed);
        self.feed.frames_written.store(frames, Ordering::Relaxed);
        self.feed.finished.store(false, Ordering::Relaxed);
        Ok(())
    }

    /// Let the reader get ahead again before the queue is served, so a seek does not land as
    /// an underrun. Bounded, because a seek to the end of the file never fills the queue.
    fn await_prefill(&self) {
        let deadline = Instant::now() + PREFILL_TIMEOUT;
        while self.progress().queued_frames < self.queue_frames / 4
            && !self.feed.finished.load(Ordering::Relaxed)
            && !self.stop.load(Ordering::Relaxed)
            && !self.cancel.load(Ordering::Acquire)
            && Instant::now() < deadline
        {
            thread::sleep(PARK);
        }
    }

    /// Play out the closing silence, stop the callback, and join the reader thread.
    pub fn finish(mut self) -> Result<()> {
        self.output.state.silence.store(true, Ordering::Relaxed);
        thread::sleep(TAIL);
        let release = self.output.close();
        let reader = self
            .feeder
            .take()
            .map_or(Ok(()), |feeder| stop_reader(&self.stop, feeder));
        with_handback(reader, release)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(feeder) = self.feeder.take() {
            let _ = stop_reader(&self.stop, feeder);
        }
    }
}

/// One playing track, over whichever transport the device can carry it on.
pub enum Playback {
    CoreAudio(Box<Session>),
    Native(Box<NativeSession>),
}

impl Playback {
    /// PCM always uses Core Audio. DSD follows the worker's selected policy.
    pub fn open_at(
        tracks: &[TrackRef],
        index: usize,
        repeat: Repeat,
        target: &mut Target,
        options: &PlayOptions,
        stop: &Arc<AtomicBool>,
        seconds: f64,
    ) -> Result<Self> {
        let track = tracks[index].clone();
        record(format_args!(
            "opening index={index} device={} native_held={} stale={} dsd_mode={:?}",
            target.device.0,
            target.dac.is_some(),
            target.stale,
            options.dsd_mode
        ));
        crate::diagnostics::opening(&track, index, &target.name);
        let prepared = prepare_reader(stop, move || reader::open(&track))?;
        let format = prepared.format();
        record(format_args!(
            "source channels={} dsd_hz={} core_audio_hz={}",
            format.channels(),
            format.dsd().map_or(0, |dsd| dsd.rate.hz()),
            format.carrier_rate()
        ));
        if let Some(dsd) = format.dsd() {
            anyhow::ensure!(
                dsd.rate.hz() > 0 && dsd.rate.hz() % 16 == 0,
                "unsupported DSD clock {}",
                dsd.rate
            );
        }
        target.prepare_format(format, options.dsd_mode, stop)?;
        let sequence = Sequence::new(tracks, index, repeat);
        sequence.prepare(prepared);
        if target.stale && target.dac.is_none() {
            target.restore_core_audio(stop)?;
        }
        if !target.requires_native(format, options.dsd_mode, stop)? {
            record(format_args!(
                "route carrier={} requested_hz={}",
                format.carrier_name(),
                format.carrier_rate()
            ));
            // Core Audio cannot see a DAC this process is holding for native DSD, so a claim
            // carried over from an earlier track ends here.
            target.restore_core_audio(stop)?;
            if options.exclusive {
                target.wait_for_restart(stop)?;
            }
            let session = Session::open_retrying(&sequence, target, options, stop, seconds)?;
            return Ok(Self::CoreAudio(Box::new(session)));
        }
        // The native path takes both audio interfaces away from usbaudiod for the whole
        // track, which is heavier than hog mode and cannot be shared. Say so rather than
        // quietly doing the opposite of what was asked.
        anyhow::ensure!(
            format.dsd().is_some_and(|f| f.rate.hz() % 32 == 0),
            "unsupported native DSD clock for {format}"
        );
        if !options.exclusive {
            bail!(
                "Native DSD requires exclusive access to {} for {format}. Drop --shared to play this file.",
                target.name
            );
        }
        if options.buffer_frames.is_some() {
            warn!("--buffer-frames sizes the Core Audio buffer, so it does not apply natively");
        }
        if target.dac.is_none() && target.device.hog_owner().is_some() {
            bail!(
                "{} is in exclusive use. Close the other player before native DSD playback",
                target.name
            );
        }
        // Even a claim that fails may have re-enumerated the DAC, so Core Audio has to look
        // it up again before anything goes back over DoP.
        target.stale = true;
        record(format_args!(
            "route carrier=native reused={}",
            target.dac.is_some()
        ));
        let session = NativeSession::open(&sequence, target, options.buffer_ms, stop, seconds)?;
        record(format_args!(
            "native_started stream_id={} frame_hz={}",
            session.stream_id, session.info.frame_rate
        ));
        Ok(Self::Native(Box::new(session)))
    }

    fn sequence(&self) -> &Sequence {
        match self {
            Self::CoreAudio(s) => &s.sequence,
            Self::Native(s) => &s.sequence,
        }
    }

    fn samples_per_frame(&self) -> u64 {
        match self {
            Self::Native(_) => 32,
            Self::CoreAudio(s) if s.track.format.dsd().is_some() => 16,
            _ => 1,
        }
    }

    fn segment(&self, frames: u64) -> Segment {
        self.sequence()
            .locate(frames.saturating_mul(self.samples_per_frame()))
    }

    pub fn joins(&self) -> u64 {
        self.sequence().joins()
    }

    pub fn index(&self) -> usize {
        self.segment(self.raw_progress().frames_played).index
    }

    pub fn track(&self) -> TrackInfo {
        self.segment(self.raw_progress().frames_played).info
    }

    pub fn insertion_index(&self) -> usize {
        match self {
            Self::Native(session) => session.committed_index(),
            Self::CoreAudio(_) => self.index(),
        }
    }

    pub fn edit(
        &self,
        tracks: &[TrackRef],
        previous: &[Option<usize>],
        repeat: Repeat,
    ) -> Result<()> {
        if let Self::Native(session) = self {
            return session.edit(tracks, previous, repeat);
        }
        // The worker selected the occurrence at command dispatch. The output clock may
        // have ticked since then, so keep that same occurrence while remapping its index.
        let segment = self.sequence().current();
        let width = self.samples_per_frame();
        let samples = (self.raw_progress().frames_played * width).saturating_sub(segment.start);
        let elapsed = (samples as f64 / (f64::from(self.device().pcm_rate) * width as f64))
            .min(segment.info.duration);
        if self.sequence().edit(tracks, previous, repeat) {
            self.seek_current(SeekPosition::Absolute(elapsed))?;
        }
        Ok(())
    }

    pub fn device(&self) -> DeviceInfo {
        match self {
            Self::CoreAudio(session) => session.device.clone(),
            Self::Native(session) => session.device(),
        }
    }

    pub fn snapshot(&self) -> (Segment, Progress) {
        let mut progress = self.raw_progress();
        let width = self.samples_per_frame();
        let segment = self.segment(progress.frames_played);
        let samples = (progress.frames_played * width).saturating_sub(segment.start);
        progress.frames_played = samples / width;
        progress.elapsed = (samples as f64 / (self.device().pcm_rate as f64 * width as f64))
            .min(segment.info.duration);
        (segment, progress)
    }

    pub(crate) fn refill_sample(&self) -> Option<crate::output::usb::refill::Sample> {
        match self {
            Self::Native(session) => Some(session.refill_sample()),
            Self::CoreAudio(_) => None,
        }
    }

    fn raw_progress(&self) -> Progress {
        match self {
            Self::CoreAudio(session) => session.progress(),
            Self::Native(session) => session.progress(),
        }
    }

    pub fn is_complete(&self) -> bool {
        match self {
            Self::CoreAudio(session) => session.is_complete(),
            Self::Native(session) => session.is_complete(),
        }
    }

    /// Readers park at EOF to support seeking. A reader exiting mid-session is a failure.
    pub fn reader_failed_and_drained(&self) -> bool {
        let exited = match self {
            Self::CoreAudio(session) => session
                .feeder
                .as_ref()
                .is_some_and(thread::JoinHandle::is_finished),
            Self::Native(session) => session.reader_exited(),
        };
        exited && (self.is_paused() || self.raw_progress().queued_frames == 0)
    }

    pub fn failure(&self) -> Option<String> {
        match self {
            Self::Native(s) => s.failure(),
            Self::CoreAudio(s) => {
                if s.output.state.layout_failed.load(Ordering::Acquire) {
                    return Some(format!(
                        "{}: Core Audio output layout changed during playback. Check the DAC and press Play to retry",
                        s.device.name
                    ));
                }
                let ticks = s.output.state.callbacks.load(Ordering::Relaxed);
                let (previous, since) = s.heartbeat.get();
                if ticks != previous {
                    s.heartbeat.set((ticks, Instant::now()));
                } else if since.elapsed() >= Duration::from_secs(2) {
                    return Some(format!(
                        "{}: Core Audio callbacks stopped; check the DAC connection and press Play to retry",
                        s.device.name
                    ));
                }
                None
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        match self {
            Self::CoreAudio(session) => session.set_paused(paused),
            Self::Native(session) => session.set_paused(paused),
        }
    }

    pub fn is_paused(&self) -> bool {
        match self {
            Self::CoreAudio(session) => session.is_paused(),
            Self::Native(session) => session.is_paused(),
        }
    }

    /// Move to a position within the recording.
    pub fn seek(&self, position: SeekPosition, expected_index: Option<usize>) -> Result<()> {
        let (segment, progress) = self.snapshot();
        // A callback can cross a track boundary since the worker dispatched the
        // command. Validate the occurrence against the snapshot used for this seek.
        if expected_index.is_some_and(|index| index != segment.index) {
            return Ok(());
        }
        let elapsed = progress.elapsed;
        let seconds = match position {
            SeekPosition::Relative(delta) => elapsed + delta,
            SeekPosition::Absolute(seconds) => seconds,
        };
        self.seek_current(SeekPosition::Absolute(
            seconds.clamp(0.0, segment.info.duration),
        ))
    }

    fn seek_current(&self, position: SeekPosition) -> Result<()> {
        match self {
            Self::CoreAudio(session) => session.seek(position),
            Self::Native(session) => session.seek(position),
        }
    }

    /// Stop playing and give the target its DAC back, so the next track finds it held.
    pub fn finish(self, target: &mut Target) -> Result<()> {
        let native = matches!(&self, Self::Native(_));
        let format = match &self {
            Self::CoreAudio(session) => session.track.format,
            Self::Native(session) => AudioFormat::Dsd(session.info.format),
        };
        let result = match self {
            Self::CoreAudio(session) => {
                // A drained stream advances automatically. Only an interrupted
                // stream needs time after finish drops the exclusive output.
                let interrupted = session.device.exclusive && !session.is_complete();
                let startup = session.startup;
                let original_rate = session.output.original_rate();
                let result = session.finish();
                if interrupted {
                    target.restart = Some(Restart {
                        released: Instant::now(),
                        startup,
                        original_rate,
                    });
                }
                result
            }
            Self::Native(session) => {
                record(format_args!(
                    "native_finish_begin stream_id={} frame_hz={}",
                    session.stream_id, session.info.frame_rate
                ));
                let (dac, result) = session.finish();
                record(format_args!(
                    "native_finish_end ok={} held={}",
                    result.is_ok(),
                    dac.is_some()
                ));
                target.dac = dac;
                result
            }
        };
        target.previous_output = Some(PreviousOutput {
            native,
            format,
            released: Instant::now(),
        });
        result
    }
}

/// Play one recording, printing progress until it ends or `stop` is set.
pub fn play(
    playlist: &[TrackRef],
    index: usize,
    target: &mut Target,
    options: &PlayOptions,
    stop: &Arc<AtomicBool>,
) -> Result<usize> {
    let session = Playback::open_at(playlist, index, Repeat::Off, target, options, stop, 0.0)?;
    let mut current = index;
    let track = &playlist[index];
    let info = session.track();
    let device = session.device();
    warn_about_volume(&device);

    println!("{}  {}  {}", track.label(), info.format, info.container);
    println!(
        "  -> {}: {} {} Hz, {} frame buffer, {}, {}{}",
        device.name,
        device.carrier,
        device.pcm_rate,
        device.buffer_frames,
        device.transport,
        if device.exclusive {
            "exclusive"
        } else {
            "shared"
        },
        if device.mixing_disabled {
            ", mixing off"
        } else {
            ""
        }
    );

    let mut shown = u64::MAX;
    let mut failure = None;
    while !stop.load(Ordering::Relaxed) {
        let (segment, progress) = session.snapshot();
        let index = segment.index;
        crate::diagnostics::observe(
            &playlist[index],
            index,
            &segment.info,
            &device,
            progress,
            false,
            session.refill_sample(),
        );
        if current != index {
            let track = session.track();
            println!(
                "\n{}  {}  {}",
                playlist[index].label(),
                track.format,
                track.container
            );
            current = index;
        }
        if session.reader_failed_and_drained() {
            break;
        }

        if let Some(reason) = session.failure() {
            failure = Some(reason);
            break;
        }
        if session.is_complete() {
            break;
        }
        if progress.elapsed as u64 != shown {
            shown = progress.elapsed as u64;
            print_progress(progress.elapsed, session.track().duration);
        }
        thread::sleep(POLL);
    }

    let frame_rate = device.pcm_rate;
    let (last, progress) = session.snapshot();
    let dropouts = progress.underrun_frames;
    let elapsed = progress.elapsed;
    let duration = last.info.duration;
    current = last.index;
    session.finish(target)?;
    print_progress(elapsed, duration);
    println!();

    if let Some(reason) = failure {
        bail!("{reason}");
    }

    if dropouts > 0 {
        eprintln!(
            "  {dropouts} frames of silence filled underruns ({:.0} ms); raise --buffer-ms",
            dropouts as f64 * 1000.0 / f64::from(frame_rate)
        );
    }
    Ok(current + 1)
}

fn print_progress(elapsed: f64, duration: f64) {
    print!("\r  {} / {}   ", clock(elapsed), clock(duration));
    use std::io::Write;
    let _ = std::io::stdout().flush();
}

pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// A software volume scales the samples, which destroys the DoP markers and quietly changes
/// PCM. Integer transport has no gain stage at all, and a DAC that applies its own volume
/// never sees one either, so the warning is only worth making when the samples pass through
/// Core Audio as float.
fn warn_about_volume(device: &DeviceInfo) {
    let Some(volume) = device.volume else {
        return;
    };
    if volume < 1.0 {
        eprintln!(
            "warning: device volume is {:.0}%. If macOS applies it in software the samples no \
             longer reach the DAC untouched; if the DAC applies it itself, playback is \
             bit-perfect all the same.",
            volume * 100.0
        );
    }
}

fn spawn_feeder(
    source: Arc<Mutex<Source>>,
    mut producer: Producer<i32>,
    feed: Arc<FeedState>,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<Result<()>> {
    thread::spawn(move || {
        let channels = {
            let source = source.lock().unwrap_or_else(PoisonError::into_inner);
            source.format().channels() as usize
        };
        let mut carried = Vec::new();
        let result = feed_loop(&source, &mut producer, &feed, &stop, channels, &mut carried);
        feed.finished.store(true, Ordering::Relaxed);
        result
    })
}

/// Read, pack, and queue until the recording ends or `stop` is set.
///
/// The source stays locked for as long as a chunk is in flight, so a seek that takes it back
/// knows nothing read from the old position is still on its way to the queue. Both waits give
/// it up as soon as a seek asks.
fn feed_loop(
    source: &Mutex<Source>,
    producer: &mut Producer<i32>,
    feed: &FeedState,
    stop: &AtomicBool,
    channels: usize,
    carried: &mut Vec<i32>,
) -> Result<()> {
    while !stop.load(Ordering::Relaxed) {
        let mut source = source.lock().unwrap_or_else(PoisonError::into_inner);
        // Check under the same lock as reposition, so the first read at the new
        // position cannot be discarded by queue() while the seek is still pending.
        if feed.seeking.load(Ordering::Relaxed) {
            drop(source);
            thread::sleep(PARK);
            continue;
        }
        carried.clear();
        let count = source.read(carried)?;
        if count == 0 {
            // The end of the recording, not the end of the thread: a seek back into the
            // track still has to find a reader.
            feed.finished.store(true, Ordering::Relaxed);
            drop(source);
            thread::sleep(PARK);
            continue;
        }
        queue(producer, feed, stop, carried, channels)?;
    }
    Ok(())
}

/// Hand `samples` to the ring, waiting for room. A stop or a seek gives up on whatever is
/// left, which the queue it would have joined is dropping anyway.
fn queue(
    producer: &mut Producer<i32>,
    feed: &FeedState,
    stop: &AtomicBool,
    samples: &[i32],
    channels: usize,
) -> Result<()> {
    let mut offset = 0;
    while offset < samples.len() {
        if stop.load(Ordering::Relaxed) || feed.seeking.load(Ordering::Relaxed) {
            return Ok(());
        }
        let free = producer.slots() / channels * channels;
        if free == 0 {
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        let take = free.min(samples.len() - offset);
        let chunk = producer.write_chunk_uninit(take)?;
        chunk.fill_from_iter(samples[offset..offset + take].iter().copied());
        offset += take;
        feed.frames_written
            .fetch_add((take / channels) as u64, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::player::{SeekPosition, seek_to};

    #[test]
    fn repeated_stream_failure_preserves_a_distinct_handback_failure() {
        use crate::output::usb::device::HandbackFailure;
        let failure = || Err::<(), _>(anyhow::anyhow!("Missed USB deadline"));
        let once = super::with_handback(failure(), failure()).unwrap_err();
        assert_eq!(format!("{once:#}"), "Missed USB deadline");
        let cleanup = super::with_handback(
            failure(),
            Err(HandbackFailure("release failed".into()).into()),
        );
        let both = super::with_handback(failure(), cleanup).unwrap_err();
        assert_eq!(format!("{both:#}"), "Missed USB deadline: release failed");
        assert!(both.is::<HandbackFailure>());
    }

    #[test]
    fn active_and_paused_dop_seek_close_while_the_source_is_locked() {
        use super::*;
        use crate::output::stream::lifecycle_tests::{calls, inject, output};
        use std::sync::mpsc::channel;
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("offline.dsf");
        std::fs::write(&path, reader::dsf::tests::dsf_file(8, 64, 1)).unwrap();
        for paused in [false, true] {
            inject(&[]);
            let sequence = Sequence::new(
                &[TrackRef::file(path.clone())],
                0,
                crate::engine::Repeat::Off,
            );
            let source = Arc::new(Mutex::new(sequence.source(16).unwrap()));
            let session = Session {
                cancel: Arc::new(AtomicBool::new(false)),
                startup: Duration::ZERO,
                track: sequence.current().info,
                sequence,
                heartbeat: std::cell::Cell::new((0, Instant::now())),
                output: output(true),
                source: source.clone(),
                feeder: None,
                feed: Arc::default(),
                stop: Arc::default(),
                queue_frames: 64,
                device: DeviceInfo {
                    stream_id: 1,
                    output_channels: 2,
                    storage_bits: 32,
                    usb: None,
                    name: "simulated".into(),
                    carrier: "DoP",
                    bits: 24,
                    pcm_rate: 176400,
                    buffer_frames: 64,
                    transport: "integer",
                    exclusive: true,
                    mixing_disabled: true,
                    volume: None,
                },
            };
            session.set_paused(paused);
            let (locked, ready) = channel();
            let token = session.cancel.clone();
            let state = session.output.state.clone();
            let (send, done) = channel();
            let owner = thread::spawn(move || {
                let _held = source.lock().unwrap();
                locked.send(()).unwrap();
                let deadline = Instant::now() + Duration::from_secs(2);
                while !state.seeking.load(Ordering::Acquire) {
                    assert!(Instant::now() < deadline);
                    thread::sleep(PARK);
                }
                assert_eq!(state.paused.load(Ordering::Acquire), paused);
                let start = Instant::now();
                token.store(true, Ordering::Release);
                done.recv_timeout(Duration::from_millis(750)).unwrap();
                assert!(state.silence.load(Ordering::Acquire));
                assert_eq!(Arc::strong_count(&state), 1);
                eprintln!(
                    "simulated DoP paused={paused}, cancel through close: {:?}",
                    start.elapsed()
                );
            });
            ready.recv_timeout(Duration::from_secs(2)).unwrap();
            let result = session.seek(SeekPosition::Absolute(0.0));
            assert!(result.unwrap_err().is::<PlaybackCancelled>());
            let mut target = offline_target();
            let format = session.track.format;
            Playback::CoreAudio(Box::new(session))
                .finish(&mut target)
                .unwrap();
            assert_eq!(target.previous_output.unwrap().format, format);
            send.send(()).unwrap();
            assert_eq!(calls(), ["stop", "destroy"]);
            owner.join().unwrap();
        }
    }

    pub(crate) fn offline_target() -> super::Target {
        use super::*;
        Target {
            device: Device(0),
            uid: "absent".into(),
            name: "absent".into(),
            dop_rates: vec![],
            unprobed_rates: None,
            probed_rates: vec![],
            dac: None,
            stale: true,
            restart: None,
            previous_output: None,
        }
    }

    #[test]
    fn dsd_modes_respect_the_carrier_and_leave_pcm_alone() {
        use super::*;
        use DsdMode::*;
        let mut target = offline_target();
        let stop = AtomicBool::new(false);
        target.dop_rates = vec![(176_400, 2), (352_800, 2), (705_600, 2)];
        target.unprobed_rates = Some(vec![]);
        for hz in [2_822_400, 5_644_800, 11_289_600] {
            let dsd = stereo_dsd(hz);
            assert!(!target.requires_native(dsd, Automatic, &stop).unwrap());
            assert!(!target.requires_native(dsd, DopOnly, &stop).unwrap());
            assert!(target.requires_native(dsd, NativeOnly, &stop).unwrap());
        }
        let fast = stereo_dsd(22_579_200);
        assert!(target.requires_native(fast, Automatic, &stop).unwrap());
        assert!(target.requires_native(fast, NativeOnly, &stop).unwrap());
        assert!(target.requires_native(fast, DopOnly, &stop).is_err());
        let pcm = AudioFormat::Pcm(crate::audio::PcmFormat {
            rate: 96_000,
            bits: 24,
            channels: 2,
        });
        for mode in [Automatic, DopOnly, NativeOnly] {
            assert!(!target.requires_native(pcm, mode, &stop).unwrap());
        }
    }

    #[test]
    fn native_only_skips_even_unadvertised_dop_probes() {
        use super::*;
        let mut target = offline_target();
        target.unprobed_rates = Some(vec![176_400]);
        // A probe on this stale target would attempt HAL rediscovery.
        let stop = AtomicBool::new(true);
        assert!(
            target
                .requires_native(stereo_dsd(2_822_400), DsdMode::NativeOnly, &stop)
                .unwrap()
        );
        assert_eq!(target.unprobed_rates, Some(vec![176_400]));
        assert!(target.stale);
    }

    #[test]
    fn dop_only_rejects_an_unavailable_carrier_before_native_acquisition() {
        use super::*;
        let dir = crate::test_dir::tempdir().unwrap();
        let path = dir.path().join("dsd512.dsf");
        let mut file = reader::dsf::tests::dsf_file(8, 64, 1);
        file[56..60].copy_from_slice(&22_579_200u32.to_le_bytes());
        std::fs::write(&path, file).unwrap();
        let mut target = offline_target();
        target.stale = false;
        target.dop_rates = vec![(705_600, 2), (192_000, 2)];
        target.unprobed_rates = Some(vec![]);
        let stop = Arc::new(AtomicBool::new(false));
        assert!(
            target
                .carries_dop(DsdRate::new(11_289_600), 2, &stop)
                .unwrap()
        );
        assert!(
            !target
                .carries_dop(DsdRate::new(11_289_600), 6, &stop)
                .unwrap()
        );
        assert!(
            target
                .carries_dop(DsdRate::new(3_072_000), 2, &stop)
                .unwrap()
        );
        let options = PlayOptions {
            dsd_mode: DsdMode::DopOnly,
            exclusive: true,
            buffer_ms: None,
            buffer_frames: None,
        };
        let result = Playback::open_at(
            &[TrackRef::file(path)],
            0,
            Repeat::Off,
            &mut target,
            &options,
            &stop,
            0.0,
        );
        let error = result
            .err()
            .expect("DoP cannot carry this rate")
            .to_string();
        assert!(
            error.contains("DSD512") && error.contains("DSD mode"),
            "{error}"
        );
        assert!(!target.stale && target.dac.is_none());
    }

    fn stereo_dsd(rate: u32) -> crate::audio::AudioFormat {
        crate::audio::AudioFormat::Dsd(crate::dsd::DsdFormat {
            rate: crate::dsd::DsdRate::new(rate),
            channels: 2,
        })
    }

    #[test]
    fn format_gap_precedes_native_routing_even_after_queue_replacement() {
        use super::*;
        let dir = crate::test_dir::tempdir().unwrap();
        let (track, _) = crate::sequence::tests::fixture(dir.path(), "512.dsf", 64, 22_579_200, 2);
        let mut target = offline_target();
        target.stale = false;
        target.unprobed_rates = Some(vec![]);
        let released = Instant::now();
        target.previous_output = Some(PreviousOutput {
            native: false,
            format: stereo_dsd(2_822_400),
            released,
        });
        // DoP-only rejects this synthetic track before any actual USB access.
        let result = Playback::open_at(
            &[track],
            0,
            Repeat::Off,
            &mut target,
            &PlayOptions {
                dsd_mode: DsdMode::DopOnly,
                exclusive: true,
                buffer_ms: None,
                buffer_frames: None,
            },
            &Arc::default(),
            0.0,
        );
        assert!(result.err().unwrap().to_string().contains("DSD mode"));
        assert!(released.elapsed() >= FORMAT_CHANGE_GAP);
        assert!(target.dac.is_none() && !target.stale);
    }

    #[test]
    fn load_applies_new_policy_without_losing_the_last_release() {
        use super::*;
        let dir = crate::test_dir::tempdir().unwrap();
        let (track, _) = crate::sequence::tests::fixture(dir.path(), "mode.dsf", 64, 22_579_200, 2);
        let mut target = offline_target();
        target.stale = false;
        target.unprobed_rates = Some(vec![]);
        let released = Instant::now();
        target.previous_output = Some(PreviousOutput {
            native: true,
            format: stereo_dsd(22_579_200),
            released,
        });
        let mut worker = crate::engine::Engine::spawn(
            target,
            PlayOptions {
                dsd_mode: DsdMode::NativeOnly,
                exclusive: true,
                buffer_ms: None,
                buffer_frames: None,
            },
        );
        worker.load_at(vec![track], 0, 0.0, Some(DsdMode::DopOnly));
        let status = worker.wait_status(&AtomicBool::new(false)).unwrap();
        assert!(status.error.unwrap().contains("DSD mode"));
        assert!(released.elapsed() >= FORMAT_CHANGE_GAP);
        worker.shutdown().unwrap();
    }

    #[test]
    fn format_change_uses_the_original_deadline_across_stop_and_replacement() {
        use super::*;
        let mut target = offline_target();
        let stop = Arc::new(AtomicBool::new(false));
        let slow = stereo_dsd(2_822_400);
        let released = Instant::now();
        target.previous_output = Some(PreviousOutput {
            native: false,
            format: stereo_dsd(22_579_200),
            released,
        });
        let cancel = stop.clone();
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            cancel.store(true, Ordering::Release);
        });
        assert!(
            target
                .prepare_format(slow, DsdMode::DopOnly, &stop)
                .unwrap_err()
                .is::<PlaybackCancelled>()
        );
        thread.join().unwrap();
        assert_eq!(target.previous_output.unwrap().released, released);
        stop.store(false, Ordering::Release);
        // Simulate the time spent stopped or opening the new source.
        target.previous_output.as_mut().unwrap().released -= FORMAT_CHANGE_GAP;
        let start = Instant::now();
        target
            .prepare_format(slow, DsdMode::DopOnly, &stop)
            .unwrap();
        assert!(start.elapsed() < FORMAT_CHANGE_GAP);
    }

    #[test]
    fn route_changes_wait_even_at_the_same_rate() {
        use super::*;
        let mut target = offline_target();
        let format = stereo_dsd(2_822_400);
        let cancelled = AtomicBool::new(true);
        target.dop_rates.push((176_400, 2));
        for native in [false, true] {
            target.previous_output = Some(PreviousOutput {
                native,
                format,
                released: Instant::now(),
            });
            for mode in [DsdMode::Automatic, DsdMode::NativeOnly, DsdMode::DopOnly] {
                let wait = native != (mode == DsdMode::NativeOnly);
                assert_eq!(
                    target.prepare_format(format, mode, &cancelled).is_err(),
                    wait
                );
            }
        }
        target.dop_rates.clear();
        assert!(
            target
                .prepare_format(format, DsdMode::Automatic, &cancelled)
                .is_err()
        );
        target.unprobed_rates = Some(vec![]);
        target
            .prepare_format(format, DsdMode::Automatic, &cancelled)
            .unwrap();
    }

    #[test]
    fn unchanged_transport_only_needs_a_gap_for_a_changed_format() {
        use super::*;
        let mut target = offline_target();
        let stereo = stereo_dsd(2_822_400);
        let stop = AtomicBool::new(false);
        let start = Instant::now();
        target
            .prepare_format(stereo, DsdMode::DopOnly, &stop)
            .unwrap();
        target.previous_output = Some(PreviousOutput {
            native: false,
            format: stereo,
            released: start,
        });
        target
            .prepare_format(stereo, DsdMode::DopOnly, &stop)
            .unwrap();
        assert!(start.elapsed() < FORMAT_CHANGE_GAP);

        // A cancelled wait must return before any device lookup or rate probe.
        stop.store(true, Ordering::Release);
        let pcm = crate::audio::PcmFormat {
            channels: 2,
            rate: 176_400,
            bits: 24,
        };
        let surround = AudioFormat::Dsd(crate::dsd::DsdFormat {
            channels: 6,
            ..stereo.dsd().unwrap()
        });
        for (from, to) in [
            (stereo_dsd(11_289_600), stereo),
            (stereo, surround),
            (stereo, AudioFormat::Pcm(pcm)),
            (
                AudioFormat::Pcm(pcm),
                AudioFormat::Pcm(crate::audio::PcmFormat { bits: 16, ..pcm }),
            ),
        ] {
            target.previous_output = Some(PreviousOutput {
                native: false,
                format: from,
                released: start,
            });
            assert!(
                target
                    .prepare_format(to, DsdMode::DopOnly, &stop)
                    .unwrap_err()
                    .is::<PlaybackCancelled>()
            );
        }
    }

    #[test]
    fn restart_wait_tracks_startup_and_restoration_with_a_finite_limit() {
        use super::*;
        let fast = Restart {
            released: Instant::now(),
            startup: Duration::from_millis(4),
            original_rate: 44100.0,
        };
        assert!(!fast.ready(Duration::from_millis(7), |_| panic!("too early")));
        assert!(fast.ready(Duration::from_millis(8), |rate| rate == 44100.0));
        assert!(!fast.ready(Duration::from_millis(200), |_| false));
        assert!(fast.ready(MAX_RESTART_WAIT, |_| panic!("timed out")));
        let slow = Restart {
            startup: Duration::from_millis(601),
            ..fast
        };
        assert!(!slow.ready(Duration::from_millis(999), |_| true));
        assert!(slow.ready(MAX_RESTART_WAIT, |_| false));
    }

    #[test]
    fn cancelled_restart_keeps_only_the_unelapsed_interval() {
        use super::*;
        let mut target = offline_target();
        let stop = AtomicBool::new(false);
        target.wait_for_restart(&stop).unwrap();
        let released = Instant::now();
        target.restart = Some(Restart {
            released,
            startup: MAX_RESTART_WAIT,
            original_rate: 44100.0,
        });
        stop.store(true, Ordering::Release);
        assert!(
            target
                .wait_for_restart(&stop)
                .unwrap_err()
                .is::<PlaybackCancelled>()
        );
        assert_eq!(target.restart.unwrap().released, released);
        assert!(
            sleep_until_or_cancel(&stop, released + SETTLE)
                .unwrap_err()
                .is::<PlaybackCancelled>()
        );
        stop.store(false, Ordering::Release);
        target.restart.as_mut().unwrap().released -= MAX_RESTART_WAIT;
        target.wait_for_restart(&stop).unwrap();
        assert!(target.restart.is_none());
    }

    #[test]
    fn replacement_interrupts_stalled_dsf_and_iso_before_late_completion() {
        use super::*;
        use std::os::unix::fs::OpenOptionsExt;
        let dir = crate::test_dir::tempdir().unwrap();
        let mut engine = offline_engine();
        for i in 0..8 {
            let disc = i % 2 == 1;
            let path = dir
                .path()
                .join(format!("{i}.{}", if disc { "iso" } else { "dsf" }));
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            let track = if disc {
                TrackRef::of_disc(path.clone(), 1)
            } else {
                TrackRef::file(path.clone())
            };
            engine.load(vec![track], 0);
            let deadline = Instant::now() + Duration::from_secs(3);
            let writer = loop {
                if let Ok(w) = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&path)
                {
                    break w;
                }
                assert!(Instant::now() < deadline, "reader did not open FIFO");
                thread::sleep(PARK);
            };
            let start = Instant::now();
            let missing = format!("replacement-{i}.dsf");
            engine.load(vec![TrackRef::file(missing.clone().into())], 0);
            let result = engine
                .barrier()
                .unwrap()
                .recv_timeout(Duration::from_millis(750));
            eprintln!("replacement {i}: {:?}", start.elapsed());
            drop(writer);
            result.expect("replacement waited on the previous file");
            assert!(
                engine
                    .synchronized_status()
                    .unwrap()
                    .error
                    .unwrap()
                    .contains(&missing)
            );
            engine.stop();
        }
        engine.shutdown().unwrap();
    }

    #[test]
    fn cancellation_during_source_lock_or_seek_releases_owner_before_reader() {
        use super::*;
        use std::sync::mpsc::channel;
        for locked in [false, true] {
            let stop = Arc::new(AtomicBool::new(false));
            let token = stop.clone();
            let source = Arc::new(Mutex::new(()));
            let held = locked.then(|| source.lock().unwrap());
            let reader = source.clone();
            let (enter, entered) = channel();
            let (release, gate) = channel();
            let (send, recv) = channel();
            let owner = thread::spawn(move || {
                if locked {
                    enter.send(()).unwrap();
                }
                let result = seek_reader(&token, &reader, move |_| {
                    if !locked {
                        enter.send(()).unwrap();
                        gate.recv().unwrap();
                    }
                    Ok(777)
                });
                send.send(result).unwrap();
            });
            entered.recv_timeout(Duration::from_secs(2)).unwrap();
            let start = Instant::now();
            stop.store(true, Ordering::Release);
            let result = recv.recv_timeout(Duration::from_millis(750));
            eprintln!("blocked lock={locked}: {:?}", start.elapsed());
            drop(held);
            let _ = release.send(());
            owner.join().unwrap();
            assert!(result.unwrap().unwrap_err().is::<PlaybackCancelled>());
            let deadline = Instant::now() + Duration::from_secs(2);
            while Arc::strong_count(&source) != 1 {
                assert!(Instant::now() < deadline);
                thread::sleep(PARK);
            }
        }
    }

    pub(crate) fn offline_engine() -> crate::engine::Engine {
        use super::*;
        crate::engine::Engine::spawn(
            offline_target(),
            PlayOptions {
                dsd_mode: DsdMode::Automatic,
                exclusive: true,
                buffer_ms: Some(10),
                buffer_frames: None,
            },
        )
    }

    #[test]
    fn stop_and_quit_interrupt_a_worker_reading_a_stalled_file() {
        use super::*;
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::mpsc::channel;
        let dir = crate::test_dir::tempdir().unwrap();
        for (quit, barrier) in [(false, false), (true, false), (false, true), (true, true)] {
            let path = dir
                .path()
                .join(format!("quit-{quit}-barrier-{barrier}.dsf"));
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );

            let mut engine = offline_engine();
            engine.load(vec![TrackRef::file(path.clone())], 0);
            // Opening the write end succeeds only once the real media reader is present.
            let deadline = Instant::now() + Duration::from_secs(3);
            let writer = loop {
                if let Ok(writer) = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&path)
                {
                    break writer;
                }
                assert!(Instant::now() < deadline, "reader did not open the FIFO");
                thread::sleep(PARK);
            };
            let (send, done) = channel();
            let worker = thread::spawn(move || {
                if barrier {
                    let interrupt = AtomicBool::new(true);
                    let state = engine.wait_status(&interrupt).unwrap();
                    assert!(state.error.is_none());
                    assert_eq!(state.state, crate::engine::State::Stopped);
                }
                if quit {
                    engine.shutdown().unwrap();
                } else {
                    engine.stop();
                    let state = engine.synchronized_status().unwrap();
                    assert_eq!(state.state, crate::engine::State::Stopped);
                    assert!(state.error.is_none());
                    // A later Play gets a fresh token and reaches the reader.
                    engine.load(vec![TrackRef::file("missing-after-stop.flac".into())], 0);
                    assert!(
                        engine
                            .synchronized_status()
                            .unwrap()
                            .error
                            .unwrap()
                            .contains("missing-after-stop")
                    );
                }
                send.send(()).unwrap();
            });
            let result = done.recv_timeout(Duration::from_secs(2));
            drop(writer);
            worker.join().unwrap();
            result.expect("Stop/Quit waited for the blocked file");
        }
    }

    #[test]
    fn cancelling_prefill_releases_ownership_while_the_reader_is_still_blocked() {
        use super::*;
        use std::sync::mpsc::channel;
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let (unblock, blocked) = channel();
        let (acquired, prefill) = channel();
        let (exited, reader_exited) = channel();
        let (release, released) = channel();
        let owner = thread::spawn(move || {
            let reader_stop = Arc::new(AtomicBool::new(false));
            let stopped = reader_stop.clone();
            let feeder = thread::spawn(move || {
                blocked.recv().unwrap();
                exited.send(stopped.load(Ordering::Acquire)).unwrap();
                Ok(())
            });
            acquired.send(()).unwrap();
            assert!(
                wait_prefill(&token, || false)
                    .unwrap_err()
                    .is::<PlaybackCancelled>()
            );
            stop_reader(&reader_stop, feeder).unwrap();
            release.send(()).unwrap();
        });
        prefill.recv().unwrap();
        let started = Instant::now();
        cancel.store(true, Ordering::Release);
        let result = released.recv_timeout(Duration::from_secs(2));
        eprintln!("cancel + blocked feeder join: {:?}", started.elapsed());
        unblock.send(()).unwrap();
        owner.join().unwrap();
        assert!(reader_exited.recv_timeout(Duration::from_secs(2)).unwrap());
        result.expect("ownership was retained by the stalled feeder");
    }

    #[test]
    fn failed_open_is_stopped_and_visible_through_the_actual_worker_barrier() {
        use super::*;
        use crate::engine::State;
        // This ID never reaches HAL. Opening the missing file fails before negotiation,
        // and a stale target skips the idle volume lookup.
        let dir = crate::test_dir::tempdir().unwrap();
        let track = TrackRef::file(dir.path().join("missing.dsf"));
        let engine = offline_engine();
        engine.set_repeat(Repeat::Queue);
        engine.load(vec![track], 0);
        let failed = engine.synchronized_status().unwrap();
        assert_eq!(failed.state, State::Stopped);
        assert!(failed.error.unwrap().contains("missing.dsf"));
        assert!(failed.device.is_none() && failed.track.is_none());
        engine.stop();
        assert_eq!(engine.synchronized_status().unwrap().state, State::Stopped);
        drop(engine); // orderly worker join even after acquisition was abandoned
    }

    /// One second of DSD64 carried as DoP is 176 400 frames.
    const DOP_SECOND: f64 = 176_400.0;

    #[test]
    fn a_seek_forward_lands_a_whole_number_of_seconds_on() {
        let reached = seek_to(10.0, 5.0, DOP_SECOND, 176_400 * 60);

        assert_eq!(reached, 176_400 * 15);
    }

    #[test]
    fn a_seek_back_past_the_start_lands_on_the_start() {
        let reached = seek_to(2.0, -5.0, DOP_SECOND, 176_400 * 60);

        assert_eq!(reached, 0);
    }

    #[test]
    fn a_seek_forward_past_the_end_lands_on_the_end() {
        let reached = seek_to(59.0, 5.0, DOP_SECOND, 176_400 * 60);

        assert_eq!(reached, 176_400 * 60);
    }

    #[test]
    fn a_pcm_seek_counts_in_the_files_own_sample_rate() {
        let reached = seek_to(1.0, 5.0, 96_000.0, 96_000 * 60);

        assert_eq!(reached, 96_000 * 6);
    }

    #[test]
    fn an_absolute_seek_uses_the_requested_time_even_when_playback_has_advanced() {
        let total = 176_400 * 60;
        let target = SeekPosition::Absolute(12.25);
        assert_eq!(target.target(10.0, DOP_SECOND, total), 2_160_900);
        assert_eq!(target.target(30.0, DOP_SECOND, total), 2_160_900);
        assert_eq!(
            SeekPosition::Absolute(80.0).target(30.0, DOP_SECOND, total),
            total
        );
    }
}
