use std::cmp::Reverse;
use std::os::raw::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use coreaudio_sys::{
    AudioBufferList, AudioDeviceIOProcID, AudioDeviceStart, AudioObjectID,
    AudioStreamBasicDescription, AudioStreamRangedDescription, AudioTimeStamp, OSStatus,
    kAudioFormatFlagIsNonMixable, kAudioFormatLinearPCM,
};
#[cfg(not(test))]
use coreaudio_sys::{AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceStop};
#[cfg(test)]
pub(crate) mod lifecycle_tests;
#[cfg(test)]
use lifecycle_tests::{
    create as AudioDeviceCreateIOProcID, destroy as AudioDeviceDestroyIOProcID,
    stop as AudioDeviceStop,
};
use rtrb::Consumer;
use tracing::debug;

use crate::diagnostics::handover::record;
use crate::dop::{self, Marker, SILENCE_PAYLOAD};
use crate::output::encoding::Encoding;
use crate::output::hal::{self, Device, Stream};

/// Counters the render callback publishes for the transport display.
#[derive(Debug, Default)]
pub struct PlaybackState {
    pub frames_played: AtomicU64,
    pub callbacks: AtomicU64,
    pub layout_failed: AtomicBool,
    pub eof: Arc<AtomicBool>,
    pub underrun_frames: AtomicU64,
    /// Native reader occupancy at the end of the last transfer fill, excluding USB.
    pub native_ring_frames: AtomicU64,
    pub(crate) splice: super::usb::stream::Splice,
    pub(crate) usb_start: super::usb::stream::Startup,
    /// Set to drop whatever is queued and send carrier silence, so playback ends without a pop.
    pub silence: AtomicBool,
    /// Set to hold the queue where it is and send carrier silence, so a DSD stream keeps lock.
    pub paused: AtomicBool,
    /// Set while a seek is being served: the queue is left alone and a short read is not an
    /// underrun, because the reader is repositioning rather than falling behind.
    pub seeking: AtomicBool,
    /// Set to drop everything queued, which the render path does and then clears. Only ever
    /// set while the reader is parked, so one pass empties the queue.
    pub flush: AtomicBool,
}

/// How long a seek waits for the render path to drop what is queued.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(200);

impl PlaybackState {
    /// Drop whatever is queued and wait for it, because only the render path owns the
    /// consuming end. A render path that has already stopped never clears the flag, so the
    /// wait is bounded: a moment of stale audio beats a transport that will not move.
    pub fn drop_queued(&self) -> Result<()> {
        self.flush.store(true, Ordering::Release);
        let deadline = Instant::now() + FLUSH_TIMEOUT;
        while self.flush.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                self.flush.store(false, Ordering::Release);
                bail!("output callback stopped responding during seek");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}

/// How the samples waiting in the queue reach the DAC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carrier {
    /// DSD payloads, which the callback wraps in alternating-marker DoP frames.
    Dop,
    /// The container's own PCM codes, written out as they stand.
    Pcm,
}

impl Carrier {
    /// What the callback sends when there is nothing queued: DSD silence under a marker, or
    /// PCM zero. Either way the DAC keeps its lock and nothing pops.
    const fn silence(self) -> i32 {
        match self {
            Self::Dop => SILENCE_PAYLOAD as i32,
            Self::Pcm => 0,
        }
    }
}

struct IoContext {
    consumer: Consumer<i32>,
    channels: usize,
    stream_index: usize,
    output_channels: usize,
    encoding: Encoding,
    carrier: Carrier,
    marker: Marker,
    state: Arc<PlaybackState>,
}

impl IoContext {
    fn fill(&mut self, out: &mut [u8], stream_channels: usize) {
        let stride = self.encoding.bytes_per_sample() * self.output_channels;
        if self.state.layout_failed.load(Ordering::Relaxed)
            || stream_channels != self.output_channels
            || stream_channels < self.channels
            || stride == 0
            || out.len() % stride != 0
        {
            out.fill(0);
            self.state.layout_failed.store(true, Ordering::Release);
            return;
        }
        let Self {
            consumer,
            channels,
            encoding,
            carrier,
            marker,
            state,
            ..
        } = self;
        state.callbacks.fetch_add(1, Ordering::Relaxed);
        if state.flush.load(Ordering::Acquire) {
            let queued = consumer.slots();
            if let Ok(stale) = consumer.read_chunk(queued) {
                stale.commit_all();
            }
            state.flush.store(false, Ordering::Release);
        }

        let sample_bytes = encoding.bytes_per_sample();
        let frame_bytes = sample_bytes * stream_channels;
        if frame_bytes == 0 || stream_channels == 0 {
            return;
        }
        let frames = out.len() / frame_bytes;
        let silenced = state.silence.load(Ordering::Relaxed)
            || state.paused.load(Ordering::Relaxed)
            || state.seeking.load(Ordering::Relaxed);
        let ready = if silenced {
            0
        } else {
            (consumer.slots() / *channels).min(frames)
        };
        let chunk = consumer
            .read_chunk(ready * *channels)
            .expect("counted slots are available");
        let (head, tail) = chunk.as_slices();
        let mut payloads = head.iter().chain(tail).copied();

        let mut cursor = 0;
        for _ in 0..frames {
            let marker = marker.next();
            for channel in 0..stream_channels {
                let sample = if channel < *channels {
                    payloads.next().unwrap_or_else(|| carrier.silence())
                } else {
                    carrier.silence()
                };
                let word = match carrier {
                    Carrier::Dop => dop::word(marker, sample as u16),
                    Carrier::Pcm => sample,
                };
                encoding.write(word, &mut out[cursor..cursor + sample_bytes]);
                cursor += sample_bytes;
            }
        }
        chunk.commit_all();

        state
            .frames_played
            .fetch_add(ready as u64, Ordering::Relaxed);
        if !silenced && !state.eof.load(Ordering::Relaxed) {
            state
                .underrun_frames
                .fetch_add((frames - ready) as u64, Ordering::Relaxed);
        }
    }
}

unsafe extern "C" fn io_proc(
    _device: AudioObjectID,
    _now: *const AudioTimeStamp,
    _input: *const AudioBufferList,
    _input_time: *const AudioTimeStamp,
    output: *mut AudioBufferList,
    _output_time: *const AudioTimeStamp,
    client: *mut c_void,
) -> OSStatus {
    if client.is_null() {
        return 0;
    }
    let context = unsafe { &mut *client.cast::<IoContext>() };
    if output.is_null() {
        context.state.layout_failed.store(true, Ordering::Release);
        return 0;
    }
    let list = unsafe { &mut *output };
    let buffers = unsafe {
        std::slice::from_raw_parts_mut(list.mBuffers.as_mut_ptr(), list.mNumberBuffers as usize)
    };

    if buffers
        .get(context.stream_index)
        .is_none_or(|b| b.mData.is_null() || b.mDataByteSize == 0)
    {
        context.state.layout_failed.store(true, Ordering::Release);
    }
    for (index, buffer) in buffers.iter_mut().enumerate() {
        let bytes = buffer.mDataByteSize as usize;
        if buffer.mData.is_null() || bytes == 0 {
            continue;
        }
        let data = unsafe { std::slice::from_raw_parts_mut(buffer.mData.cast::<u8>(), bytes) };
        if index == context.stream_index {
            context.fill(data, buffer.mNumberChannels as usize);
        } else {
            data.fill(0);
        }
    }
    0
}

/// How long a device gets to become startable after another track released it.
const START_TIMEOUT: Duration = Duration::from_secs(2);

/// Core Audio reports a device that is still reconfiguring as temporarily unavailable.
const EAGAIN: OSStatus = 35;

/// The device is mid-reconfiguration; the same request usually succeeds a moment later.
#[derive(Debug, thiserror::Error)]
#[error("the audio device is busy reconfiguring")]
pub struct DeviceBusy {
    /// Duration of the final synchronous call, excluding earlier short refusals.
    pub start_call: Duration,
}

impl DeviceBusy {
    pub fn blocked_for_start_timeout(&self) -> bool {
        self.start_call >= START_TIMEOUT
    }
}

/// How long a device gets to adopt a stream format.
const FORMAT_TIMEOUT: Duration = Duration::from_secs(3);

/// How long the virtual format gets to follow a non-mixable physical format.
const VIRTUAL_FORMAT_TIMEOUT: Duration = Duration::from_millis(500);
/// How long a probe waits for a rate the device does not advertise. Short, because a rate
/// the hardware really takes lands as fast as one it advertises, and a probe runs before
/// playback rather than during it.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// The DSD rates a DoP link can carry, as PCM frame rates.
pub const DOP_PCM_RATES: [u32; 8] = [
    176_400, 192_000, 352_800, 384_000, 705_600, 768_000, 1_411_200, 1_536_000,
];

fn carries_rate(ranged: &AudioStreamRangedDescription, rate: u32) -> bool {
    let wanted = f64::from(rate);
    if ranged.mFormat.mSampleRate == wanted {
        return true;
    }
    ranged.mFormat.mSampleRate == 0.0
        && ranged.mSampleRateRange.mMinimum <= wanted
        && wanted <= ranged.mSampleRateRange.mMaximum
}

/// A non-mixable format takes the Core Audio mixer out of the path, which is what makes
/// the callback receive the device's own integer samples instead of converted float.
fn is_non_mixable(format: &AudioStreamBasicDescription) -> bool {
    format.mFormatFlags & kAudioFormatFlagIsNonMixable != 0
}

/// Prefer a non-mixable integer format, then 24-bit containers, then an exact channel match.
fn score(
    format: &AudioStreamBasicDescription,
    encoding: Encoding,
    channels: u32,
    exclusive: bool,
) -> i32 {
    let mut score = 0;
    if exclusive && is_non_mixable(format) {
        score += 200;
    }
    if encoding.is_integer() {
        score += 100;
    }
    if format.mBitsPerChannel == 24 {
        score += 20;
    }
    if format.mChannelsPerFrame == channels {
        score += 10;
    }
    score
}

/// PCM rates from the DSD family that this device can carry with at least 24 bits.
pub fn supported_dop_rates(device: &Device) -> Vec<u32> {
    dop_layouts(device)
        .into_iter()
        .map(|(rate, _)| rate)
        .collect()
}

/// Keep channel capacity associated with each advertised carrier.
pub(crate) fn dop_layouts(device: &Device) -> Vec<(u32, u32)> {
    let mut rates = Vec::new();
    let Ok(streams) = device.output_streams() else {
        return rates;
    };
    for stream in streams {
        let Ok(formats) = stream.available_physical_formats() else {
            continue;
        };
        for rate in DOP_PCM_RATES {
            let channels = formats
                .iter()
                .filter(|ranged| {
                    carries_rate(ranged, rate)
                        && ranged.mFormat.mFormatID == kAudioFormatLinearPCM
                        && Encoding::from_format(&ranged.mFormat).is_ok()
                })
                .map(|r| r.mFormat.mChannelsPerFrame)
                .max()
                .unwrap_or(0);
            if channels > 0 {
                rates.push((rate, channels));
            }
        }
    }
    rates.sort_unstable_by(|a, b| b.cmp(a));
    rates.dedup_by_key(|item| item.0);
    rates.sort_unstable();
    rates
}

/// What the player asks of a device.
pub struct Request {
    pub pcm_rate: u32,
    pub channels: u16,
    pub carrier: Carrier,
    pub exclusive: bool,
    pub buffer_frames: Option<u32>,
    /// Set when `pcm_rate` came from [`probe_dop_rate`] rather than from the advertised
    /// format list, so the stream choice has to look past what the device advertises.
    pub allow_unadvertised_rate: bool,
}

/// A running DoP output: device settings taken over on open and restored on drop.
pub struct Output {
    device: Device,
    stream: Stream,
    proc_id: AudioDeviceIOProcID,
    context: *mut IoContext,
    original_format: AudioStreamBasicDescription,
    original_rate: f64,
    original_virtual: AudioStreamBasicDescription,
    original_buffer: Option<u32>,
    mixing_disabled: bool,
    hogged: bool,
    running: bool,
    closed: bool,
    restore_mixing: bool,
    /// Set when this device was the system output before exclusive use moved it away.
    displaced_output: Option<Device>,
    physical_layout: AudioStreamBasicDescription,
    virtual_layout: AudioStreamBasicDescription,
    pub encoding: Encoding,
    pub buffer_frames: u32,
    pub state: Arc<PlaybackState>,
}

// These observations never gate output. Device zero is the offline HAL fixture.
fn observe_hal(stage: &str, device: Device) {
    if device.0 == 0 || !crate::diagnostics::active() {
        return;
    }
    let owner = device.hog_mode().ok();
    let rate = device.nominal_sample_rate().ok();
    record(format_args!(
        "hal_snapshot stage={stage} device={} hog_pid={owner:?} nominal_hz={rate:?}",
        device.0
    ));
}

impl Output {
    pub fn stream_channels(&self) -> u32 {
        self.virtual_layout.mChannelsPerFrame
    }

    pub fn open(
        device: Device,
        request: &Request,
        consumer: Consumer<i32>,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let Request {
            pcm_rate,
            channels,
            carrier,
            exclusive,
            buffer_frames,
            ..
        } = *request;
        crate::player::check_cancelled(stop)?;
        let choice = choose_stream(&device, request)?;
        let (stream_index, stream) = (choice.index, choice.stream);
        let original_format = stream.physical_format()?;
        let original_rate = device.nominal_sample_rate()?;
        let original_virtual = stream.virtual_format()?;
        record(format_args!(
            "hal_selected device={} stream={} nominal_hz={original_rate} physical_hz={} virtual_hz={} requested_hz={pcm_rate}",
            device.0, stream.0, original_format.mSampleRate, original_virtual.mSampleRate
        ));
        observe_hal("before_claim", device);
        let original_buffer = buffer_frames
            .map(|_| device.buffer_frame_size())
            .transpose()?;

        let was_default_output = Device::default_output().is_ok_and(|current| current == device);
        let mut hogged = false;
        let mut mixing_disabled = false;
        let mut restore_mixing = false;
        if exclusive {
            crate::player::check_cancelled(stop)?;
            let claim = device.set_hog_mode(unsafe { libc::getpid() });
            record(format_args!("hal_claim ok={}", claim.is_ok()));
            match claim {
                Ok(()) => hogged = true,
                Err(error) => {
                    if let Some(owner) = device.hog_owner() {
                        // ESRCH means the claim outlived the process that made it; macOS
                        // reclaims those on its own, but not always immediately.
                        let alive = unsafe { libc::kill(owner, 0) } == 0;
                        let advice = if alive {
                            "quit it, or pass --shared to play alongside it"
                        } else {
                            "that process is gone, so the claim should clear shortly; retry, or \
                             unplug and replug the device"
                        };
                        bail!("the device is held exclusively by process {owner}; {advice}");
                    }
                    bail!("could not acquire exclusive Core Audio access: {error}");
                }
            }
            if device.supports_mixing_switch() {
                match device.mixing_enabled() {
                    Ok(false) => mixing_disabled = true,
                    Ok(true) => match device.set_mixing(false) {
                        Ok(()) => {
                            mixing_disabled = true;
                            restore_mixing = true;
                        }
                        Err(error) => debug!("could not disable mixing: {error}"),
                    },
                    Err(error) => debug!("could not read the mixing switch: {error}"),
                }
            }
        }

        let mut output = Self {
            device,
            stream,
            proc_id: None,
            context: std::ptr::null_mut(),
            original_format,
            original_rate,
            original_virtual,
            original_buffer,
            mixing_disabled,
            hogged,
            running: false,
            closed: false,
            restore_mixing,
            displaced_output: if was_default_output && hogged {
                Device::default_output().ok().filter(|d| *d != device)
            } else {
                None
            },
            physical_layout: original_format,
            virtual_layout: original_virtual,
            encoding: Encoding::Float32,
            buffer_frames: 0,
            state: Arc::new(PlaybackState::default()),
        };

        let setup = (|| -> Result<()> {
            let set_rate = device.set_nominal_sample_rate(f64::from(pcm_rate));
            record(format_args!(
                "set_nominal requested_hz={pcm_rate} ok={}",
                set_rate.is_ok()
            ));
            if let Err(error) = set_rate {
                debug!("nominal sample rate not settable directly: {error}");
            }
            output.physical_layout =
                adopt_format(&stream, &choice.formats, pcm_rate, FORMAT_TIMEOUT, stop)
                    .with_context(|| format!("device rejected every {pcm_rate} Hz format"))?;
            let virtual_format =
                negotiate_virtual_format(&stream, &output.physical_layout, exclusive, stop)?;
            output.virtual_layout = virtual_format;
            record(format_args!(
                "hal_configured physical_hz={} virtual_hz={} channels={}",
                output.physical_layout.mSampleRate,
                virtual_format.mSampleRate,
                virtual_format.mChannelsPerFrame
            ));
            observe_hal("configured", device);
            anyhow::ensure!(
                virtual_format.mChannelsPerFrame >= u32::from(channels),
                "virtual output has too few channels"
            );
            if virtual_format.mSampleRate != f64::from(pcm_rate) {
                bail!(
                    "device settled on {} Hz instead of {pcm_rate} Hz",
                    virtual_format.mSampleRate
                );
            }
            output.encoding = Encoding::from_format(&virtual_format)?;
            if let Some(frames) = buffer_frames {
                device.set_buffer_frame_size(frames)?;
            }
            output.buffer_frames = device.buffer_frame_size().unwrap_or(0);

            let context = Box::into_raw(Box::new(IoContext {
                consumer,
                channels: channels as usize,
                stream_index,
                output_channels: virtual_format.mChannelsPerFrame as usize,
                encoding: output.encoding,
                carrier,
                marker: Marker::new(),
                state: Arc::clone(&output.state),
            }));
            output.context = context;

            output.create_proc()
        })();
        if let Err(error) = setup {
            return crate::player::with_handback(Err(error), output.close());
        }
        Ok(output)
    }

    /// Bind the render callback to the device, replacing any previous binding.
    fn create_proc(&mut self) -> Result<()> {
        self.unbind()?;
        let mut proc_id: AudioDeviceIOProcID = None;
        let status = unsafe {
            AudioDeviceCreateIOProcID(
                self.device.0,
                Some(io_proc),
                self.context.cast::<c_void>(),
                &mut proc_id,
            )
        };
        record(format_args!(
            "hal_bind status={status} registered={}",
            proc_id.is_some()
        ));
        if status != 0 {
            bail!(
                "AudioDeviceCreateIOProcID failed: {}",
                hal::status_text(status)
            );
        }
        anyhow::ensure!(
            proc_id.is_some(),
            "AudioDeviceCreateIOProcID returned no registration"
        );
        self.proc_id = proc_id;
        Ok(())
    }

    fn reclaim(&self) -> Reclaim {
        Reclaim {
            device: self.device,
            stream: self.stream,
            format: self.original_format,
            rate: self.original_rate,
            virtual_format: self.original_virtual,
            buffer: self.original_buffer,
            restore_mixing: self.restore_mixing,
            hogged: self.hogged,
            displaced_output: self.displaced_output,
        }
    }

    pub fn start(&mut self, stop: &AtomicBool) -> Result<()> {
        self.start_with(
            stop,
            |output| {
                anyhow::ensure!(
                    same_layout(
                        &output.stream.physical_format()?,
                        &output.physical_layout,
                        true
                    ) && same_layout(
                        &output.stream.virtual_format()?,
                        &output.virtual_layout,
                        false
                    ),
                    "audio stream layout changed before playback started"
                );
                Ok(())
            },
            |device, proc| unsafe { AudioDeviceStart(device, proc) },
        )
    }

    fn start_with(
        &mut self,
        stop: &AtomicBool,
        validate: impl Fn(&Self) -> Result<()>,
        start: impl Fn(AudioObjectID, AudioDeviceIOProcID) -> OSStatus,
    ) -> Result<()> {
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            crate::player::check_cancelled(stop)?;
            validate(self)?;
            crate::player::check_cancelled(stop)?;
            record(format_args!(
                "AudioDeviceStart_begin device={} stream={}",
                self.device.0, self.stream.0
            ));
            let started = Instant::now();
            let status = start(self.device.0, self.proc_id);
            let returned = Instant::now();
            record(format_args!(
                "AudioDeviceStart_end status={status} call_us={}",
                returned.duration_since(started).as_micros()
            ));
            if status == 0 {
                self.running = true;
                return crate::player::check_cancelled(stop);
            }
            if returned >= deadline {
                if status == EAGAIN {
                    return Err(DeviceBusy {
                        start_call: returned.duration_since(started),
                    }
                    .into());
                }
                bail!("AudioDeviceStart failed: {}", hal::status_text(status));
            }
            debug!(
                "device refused to start ({}); rebinding the callback",
                hal::status_text(status)
            );
            std::thread::sleep(Duration::from_millis(50));
            crate::player::check_cancelled(stop)?;
            self.create_proc().with_context(|| {
                format!(
                    "AudioDeviceStart failed: {}. Rebind failed",
                    hal::status_text(status)
                )
            })?;
        }
    }

    fn unbind(&mut self) -> Result<(), CleanupFailure> {
        if let Some(proc) = self.proc_id.take() {
            let status = unsafe { AudioDeviceDestroyIOProcID(self.device.0, Some(proc)) };
            if status != 0 {
                self.retain_client();
                return Err(CleanupFailure(format!(
                    "AudioDeviceDestroyIOProcID failed: {}",
                    hal::status_text(status)
                )));
            }
        }
        Ok(())
    }

    // HAL may still dereference the client. Leave its Box, consumer and state
    // alive until process exit. Never register a second proc on that client.
    fn retain_client(&mut self) {
        self.state.silence.store(true, Ordering::Release);
        self.context = std::ptr::null_mut();
    }

    pub fn close(&mut self) -> Result<()> {
        let original = self.reclaim();
        self.close_with(|| restore(&original))
    }

    fn close_with(&mut self, release: impl FnOnce() -> Result<()>) -> Result<()> {
        if std::mem::replace(&mut self.closed, true) {
            return Ok(());
        }
        record(format_args!(
            "hal_close_begin device={} stream={} running={} restore_hz={}",
            self.device.0, self.stream.0, self.running, self.original_rate
        ));
        let mut errors = Vec::new();
        self.state.silence.store(true, Ordering::Release);
        if std::mem::take(&mut self.running) {
            let status = unsafe { AudioDeviceStop(self.device.0, self.proc_id) };
            record(format_args!("AudioDeviceStop_end status={status}"));
            if status != 0 {
                self.retain_client();
                errors.push(format!(
                    "AudioDeviceStop failed: {}",
                    hal::status_text(status)
                ));
            }
        }
        let unbound = self.unbind();
        record(format_args!("hal_unbind ok={}", unbound.is_ok()));
        if let Err(error) = unbound {
            errors.push(error.0);
        }
        let context = std::mem::replace(&mut self.context, std::ptr::null_mut());
        if !context.is_null() {
            // No registration, or successful stop (if started) and destroy.
            drop(unsafe { Box::from_raw(context) });
        }
        record(format_args!("hal_restore_begin"));
        let restored = release();
        record(format_args!("hal_restore_end ok={}", restored.is_ok()));
        if let Err(error) = restored {
            errors.push(format!("{error:#}"));
        }
        observe_hal("after_close", self.device);
        record(format_args!("hal_close_end ok={}", errors.is_empty()));
        if errors.is_empty() {
            Ok(())
        } else {
            Err(CleanupFailure(errors.join("; ")).into())
        }
    }

    pub fn original_rate(&self) -> f64 {
        self.original_rate
    }

    pub fn is_exclusive(&self) -> bool {
        self.hogged
    }

    pub fn mixing_disabled(&self) -> bool {
        self.mixing_disabled
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            crate::diagnostics::output_error(format!("{error:#}"));
        }
    }
}

#[derive(Debug)]
pub(crate) struct CleanupFailure(String);

impl std::fmt::Display for CleanupFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Core Audio release unconfirmed: {}", self.0)
    }
}

impl std::error::Error for CleanupFailure {}

/// State owned by this output until callbacks retire.
#[derive(Clone, Copy)]
struct Reclaim {
    device: Device,
    stream: Stream,
    format: AudioStreamBasicDescription,
    rate: f64,
    virtual_format: AudioStreamBasicDescription,
    buffer: Option<u32>,
    restore_mixing: bool,
    hogged: bool,
    displaced_output: Option<Device>,
}

fn restore(reclaim: &Reclaim) -> Result<()> {
    #[cfg(test)]
    if reclaim.device == Device(0) {
        return Ok(());
    } // simulated callback, no HAL claim
    let mut errors = Vec::new();
    // Wait for the restore to land: leaving a reconfiguration in flight makes the next
    // track's format change fail with EAGAIN.
    if let Err(error) = reclaim.stream.set_physical_format(&reclaim.format) {
        errors.push(format!("could not restore the stream format: {error}"));
    } else if let Err(error) = wait_layout(
        || reclaim.stream.physical_format(),
        &reclaim.format,
        true,
        FORMAT_TIMEOUT,
        &AtomicBool::new(false),
    ) {
        errors.push(format!("stream format did not settle back: {error}"));
    }
    if let Err(error) = reclaim.device.set_nominal_sample_rate(reclaim.rate)
        && !reclaim
            .device
            .nominal_sample_rate()
            .is_ok_and(|actual| (actual - reclaim.rate).abs() < 0.5)
    {
        errors.push(format!("could not restore the sample rate: {error}"));
    }
    if let Err(error) = reclaim.stream.set_virtual_format(&reclaim.virtual_format)
        && !reclaim
            .stream
            .virtual_format()
            .is_ok_and(|actual| same_layout(&actual, &reclaim.virtual_format, false))
    {
        errors.push(format!("could not restore virtual stream format: {error}"));
    }
    if let Some(frames) = reclaim.buffer
        && let Err(error) = reclaim.device.set_buffer_frame_size(frames)
    {
        errors.push(format!("could not restore buffer size: {error}"));
    }
    if reclaim.restore_mixing
        && let Err(error) = reclaim.device.set_mixing(true)
    {
        errors.push(format!("could not re-enable mixing: {error}"));
    }
    if reclaim.hogged
        && let Err(error) = reclaim.device.set_hog_mode(-1)
    {
        errors.push(format!("could not release exclusive access: {error}"));
    }
    // Claiming a device moves the system output elsewhere, and macOS does not move it back.
    if let Some(displaced) = reclaim.displaced_output {
        let result = Device::default_output().and_then(|current| {
            if current == displaced {
                reclaim.device.make_default_output()
            } else {
                Ok(())
            }
        });
        if let Err(error) = result {
            errors.push(format!(
                "could not restore the system output device: {error}"
            ));
        }
    }
    anyhow::ensure!(errors.is_empty(), "{}", errors.join("; "));
    Ok(())
}

/// The output stream to drive, with the formats it can carry ordered best first.
struct StreamChoice {
    index: usize,
    stream: Stream,
    formats: Vec<AudioStreamBasicDescription>,
    top_score: i32,
}

fn choose_stream(device: &Device, request: &Request) -> Result<StreamChoice> {
    let Request {
        pcm_rate,
        channels,
        exclusive,
        allow_unadvertised_rate,
        ..
    } = *request;
    let mut best: Option<StreamChoice> = None;
    for (index, stream) in device.output_streams()?.iter().enumerate() {
        let mut scored = Vec::new();
        for ranged in stream.available_physical_formats()? {
            let format = ranged.mFormat;
            if format.mChannelsPerFrame < u32::from(channels) {
                continue;
            }
            // A probed rate is one the device takes without advertising it, so the rate a
            // candidate is listed at says nothing about it: what matters is the sample
            // layout, and `adopt_format` writes the rate onto whichever layout sticks.
            if !allow_unadvertised_rate && !carries_rate(&ranged, pcm_rate) {
                continue;
            }
            let Ok(encoding) = Encoding::from_format(&format) else {
                continue;
            };
            scored.push((
                score(&format, encoding, u32::from(channels), exclusive),
                format,
            ));
        }
        scored.sort_by_key(|(score, _)| Reverse(*score));
        let Some((top_score, _)) = scored.first().copied() else {
            continue;
        };
        let mut formats: Vec<_> = scored.into_iter().map(|(_, format)| format).collect();
        keep_distinct_layouts(&mut formats);
        if best.as_ref().is_none_or(|best| top_score > best.top_score) {
            best = Some(StreamChoice {
                index,
                stream: *stream,
                formats,
                top_score,
            });
        }
    }
    best.with_context(|| {
        format!("device has no {pcm_rate} Hz, {channels} channel, 24 bit or better output format")
    })
}

/// Drop every format whose sample layout an earlier, higher scoring one already covers.
///
/// The advertised list enumerates rates against layouts, so it repeats each layout once per
/// rate. `adopt_format` overwrites the rate anyway, so a repeat is a format that has already
/// been tried, and trying it again costs another timeout for the same answer.
fn keep_distinct_layouts(formats: &mut Vec<AudioStreamBasicDescription>) {
    let mut seen = Vec::new();
    formats.retain(|format| {
        let layout = (
            format.mFormatFlags,
            format.mBitsPerChannel,
            format.mBytesPerFrame,
            format.mChannelsPerFrame,
        );
        if seen.contains(&layout) {
            return false;
        }
        seen.push(layout);
        true
    });
}

/// Try a DoP carrier rate the device does not advertise, and report whether it stuck.
///
/// `kAudioStreamPropertyAvailablePhysicalFormats` is the intersection of the streaming
/// alternate settings with the clock ranges, and that intersection is sometimes narrower
/// than what the hardware accepts. Setting the rate and reading it back is the only way to
/// tell, so the stream goes back to the format it was on whatever the answer.
pub fn probe_dop_rate(
    device: &Device,
    rate: u32,
    channels: u16,
    stop: &AtomicBool,
) -> Result<bool> {
    let Ok(streams) = device.output_streams() else {
        return Ok(false);
    };
    for stream in streams {
        let Ok(original) = stream.physical_format() else {
            continue;
        };
        let original_rate = device.nominal_sample_rate().unwrap_or(original.mSampleRate);
        if original.mChannelsPerFrame < u32::from(channels) {
            continue;
        }
        let candidates = probe_candidates(&stream, original.mChannelsPerFrame);
        if candidates.is_empty() {
            continue;
        }
        let _ = device.set_nominal_sample_rate(f64::from(rate));
        let adopted = adopt_format(&stream, &candidates, rate, PROBE_TIMEOUT, stop);
        // Some devices reject a redundant setter. The readback after the
        // existing settle interval determines whether rollback succeeded.
        let _ = stream.set_physical_format(&original);
        let rate_restore = device.set_nominal_sample_rate(original_rate);
        let rollback = wait_layout(
            || stream.physical_format(),
            &original,
            true,
            PROBE_TIMEOUT,
            &AtomicBool::new(false),
        )
        .and_then(|_| {
            if device
                .nominal_sample_rate()
                .is_ok_and(|rate| (rate - original_rate).abs() < 0.5)
            {
                Ok(())
            } else {
                rate_restore?;
                bail!("nominal rate did not return to {original_rate} Hz after DoP probe")
            }
        });
        if finish_probe(adopted.map(|_| ()), rollback)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn finish_probe(adopted: Result<()>, rollback: Result<()>) -> Result<bool> {
    if let Err(error) = rollback {
        let failure = CleanupFailure(format!("could not restore DoP probe settings: {error:#}"));
        return crate::player::with_handback(adopted.map(|_| true), Err(failure.into()));
    }
    if let Err(error) = adopted {
        debug!("device would not take an unadvertised rate: {error}");
        return Ok(false);
    }
    Ok(true)
}

/// The distinct DoP-capable layouts one stream offers, best first, at its current channel
/// count. A probe changes only the rate, so a layout with a different channel count would
/// be asking the device two questions at once.
fn probe_candidates(stream: &Stream, channels: u32) -> Vec<AudioStreamBasicDescription> {
    let Ok(formats) = stream.available_physical_formats() else {
        return Vec::new();
    };
    let mut scored = Vec::new();
    for ranged in formats {
        let format = ranged.mFormat;
        if format.mChannelsPerFrame != channels {
            continue;
        }
        let Ok(encoding) = Encoding::from_format(&format) else {
            continue;
        };
        scored.push((score(&format, encoding, channels, true), format));
    }
    scored.sort_by_key(|(score, _)| Reverse(*score));
    let mut candidates: Vec<_> = scored.into_iter().map(|(_, format)| format).collect();
    keep_distinct_layouts(&mut candidates);
    candidates
}

/// Adopt the best format the device actually accepts, at the requested rate.
fn adopt_format(
    stream: &Stream,
    candidates: &[AudioStreamBasicDescription],
    pcm_rate: u32,
    timeout: Duration,
    stop: &AtomicBool,
) -> Result<AudioStreamBasicDescription> {
    let mut last = None;
    for format in candidates {
        crate::player::check_cancelled(stop)?;
        let mut format = *format;
        format.mSampleRate = f64::from(pcm_rate);
        match stream
            .set_physical_format(&format)
            .and_then(|()| wait_layout(|| stream.physical_format(), &format, true, timeout, stop))
        {
            Ok(adopted) => return Ok(adopted),
            Err(error) => {
                debug!(
                    "device rejected {} bit format: {error}",
                    format.mBitsPerChannel
                );
                last = Some(error);
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("device offers no usable format at {pcm_rate} Hz")))
}

fn same_layout(
    actual: &AudioStreamBasicDescription,
    wanted: &AudioStreamBasicDescription,
    physical: bool,
) -> bool {
    let flags = if physical {
        u32::MAX
    } else {
        !kAudioFormatFlagIsNonMixable
    };
    actual.mSampleRate == wanted.mSampleRate
        && actual.mFormatID == wanted.mFormatID
        && actual.mFormatFlags & flags == wanted.mFormatFlags & flags
        && actual.mBytesPerPacket == wanted.mBytesPerPacket
        && actual.mFramesPerPacket == wanted.mFramesPerPacket
        && actual.mBytesPerFrame == wanted.mBytesPerFrame
        && actual.mChannelsPerFrame == wanted.mChannelsPerFrame
        && actual.mBitsPerChannel == wanted.mBitsPerChannel
}

fn wait_layout(
    mut read: impl FnMut() -> Result<AudioStreamBasicDescription>,
    wanted: &AudioStreamBasicDescription,
    physical: bool,
    timeout: Duration,
    stop: &AtomicBool,
) -> Result<AudioStreamBasicDescription> {
    let deadline = Instant::now() + timeout;
    loop {
        crate::player::check_cancelled(stop)?;
        let actual = read()?;
        if same_layout(&actual, wanted, physical) {
            return Ok(actual);
        }
        if Instant::now() >= deadline {
            bail!(
                "stream did not adopt the requested {} Hz, {}-bit, {}-channel layout",
                wanted.mSampleRate,
                wanted.mBitsPerChannel,
                wanted.mChannelsPerFrame
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn negotiate_virtual_format(
    stream: &Stream,
    physical: &AudioStreamBasicDescription,
    exclusive: bool,
    stop: &AtomicBool,
) -> Result<AudioStreamBasicDescription> {
    if is_non_mixable(physical) {
        return wait_layout(
            || stream.virtual_format(),
            physical,
            false,
            VIRTUAL_FORMAT_TIMEOUT,
            stop,
        );
    }
    let mut wanted = stream.virtual_format()?;
    if exclusive
        && Encoding::from_format(physical)?.is_integer()
        && !same_layout(&wanted, physical, false)
        && stream.set_virtual_format(physical).is_ok()
    {
        wanted = *physical;
    }
    wanted.mSampleRate = physical.mSampleRate;
    wait_layout(
        || stream.virtual_format(),
        &wanted,
        false,
        VIRTUAL_FORMAT_TIMEOUT,
        stop,
    )
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use rtrb::RingBuffer;

    use coreaudio_sys::AudioStreamBasicDescription;

    use crate::dop::{MARKER_A, MARKER_B, SILENCE_PAYLOAD, pack_planes, split_word};
    use crate::output::encoding::Encoding;
    use crate::output::stream::{Carrier, IoContext, Marker, PlaybackState, keep_distinct_layouts};
    use crate::reader::DsdSource;
    use crate::reader::dsf::DsfReader;
    use crate::reader::dsf::tests::{BLOCK, dsf_file};

    #[test]
    fn start_timeout_distinguishes_one_blocked_call_from_many_brief_refusals() {
        use super::{DeviceBusy, START_TIMEOUT};
        let blocked = |start_call| DeviceBusy { start_call }.blocked_for_start_timeout();
        assert!(!blocked(
            START_TIMEOUT - std::time::Duration::from_millis(1)
        ));
        assert!(blocked(START_TIMEOUT));
        assert!(blocked(std::time::Duration::from_millis(7349)));
    }

    const ENCODING: Encoding = Encoding::Signed {
        bytes: 3,
        shift: 0,
        big_endian: false,
    };

    #[test]
    fn cancellation_interrupts_format_acquisition_with_the_previous_layout_still_active() {
        use super::*;
        let wanted = advertised(176_400.0, 24, 6);
        let old = advertised(176_400.0, 32, 8);
        let stop = AtomicBool::new(false);
        let error = wait_layout(
            || {
                stop.store(true, Ordering::Release);
                Ok(old)
            },
            &wanted,
            true,
            Duration::from_secs(20),
            &stop,
        )
        .unwrap_err();
        assert!(error.is::<crate::player::PlaybackCancelled>());
    }

    #[test]
    fn a_same_rate_layout_change_waits_for_the_new_sample_representation() {
        let old = advertised(176_400.0, 24, 3);
        let new = advertised(176_400.0, 32, 4);
        for physical in [true, false] {
            let mut layouts = [old, old, new].into_iter();
            let actual = super::wait_layout(
                || Ok(layouts.next().unwrap()),
                &new,
                physical,
                std::time::Duration::from_secs(1),
                &false.into(),
            )
            .unwrap();
            assert!(super::same_layout(&actual, &new, physical));
            assert!(layouts.next().is_none());
        }
    }

    /// One advertised format, as the device would list it at `rate`.
    fn advertised(rate: f64, bits: u32, bytes: u32) -> AudioStreamBasicDescription {
        AudioStreamBasicDescription {
            mSampleRate: rate,
            mBitsPerChannel: bits,
            mBytesPerFrame: bytes * 2,
            mChannelsPerFrame: 2,
            ..Default::default()
        }
    }

    #[test]
    fn a_layout_listed_at_several_rates_is_only_worth_trying_once() {
        let mut formats = vec![
            advertised(352_800.0, 24, 3),
            advertised(352_800.0, 32, 4),
            advertised(176_400.0, 24, 3),
            advertised(44_100.0, 32, 4),
        ];
        keep_distinct_layouts(&mut formats);

        // The first of each layout survives, and the rate it was listed at is not what
        // distinguishes them: `adopt_format` overwrites that.
        assert_eq!(formats.len(), 2);
        assert_eq!(formats[0].mBitsPerChannel, 24);
        assert_eq!(formats[1].mBitsPerChannel, 32);
    }

    /// Pull a whole file through the reader and the DoP packer.
    fn payloads_of(file: Vec<u8>) -> (Vec<i32>, Vec<Vec<u8>>) {
        let mut source = DsfReader::new(Cursor::new(file)).expect("parses");
        let channels = source.format().channels as usize;
        let mut planes: Vec<Box<[u8]>> = vec![vec![0; source.chunk_bytes()].into(); channels];
        let mut payloads = Vec::new();
        let mut expected = vec![Vec::new(); channels];
        loop {
            let count = source.read(&mut planes).expect("reads");
            if count == 0 {
                return (payloads, expected);
            }
            let slices: Vec<&[u8]> = planes.iter().map(|plane| &plane[..count]).collect();
            for (channel, slice) in slices.iter().enumerate() {
                expected[channel].extend_from_slice(slice);
            }
            pack_planes(&slices, &mut payloads);
        }
    }

    pub(super) fn context(
        payloads: &[i32],
        stream_channels: usize,
    ) -> (IoContext, Arc<PlaybackState>) {
        let (mut producer, consumer) = RingBuffer::<i32>::new(payloads.len().max(1) * 2);
        for payload in payloads {
            producer.push(*payload).expect("ring has room");
        }
        let state = Arc::new(PlaybackState::default());
        let context = IoContext {
            consumer,
            channels: 2,
            stream_index: 0,
            output_channels: stream_channels,
            encoding: ENCODING,
            carrier: Carrier::Dop,
            marker: Marker::new(),
            state: Arc::clone(&state),
        };
        assert!(stream_channels >= 2);
        (context, state)
    }

    /// Decode the device buffer back into per-channel DSD bytes, checking marker alternation.
    fn decode(buffer: &[u8], stream_channels: usize, frame: &mut usize) -> Vec<Vec<u8>> {
        let mut channels = vec![Vec::new(); stream_channels];
        for chunk in buffer.chunks_exact(3 * stream_channels) {
            let expected = if *frame % 2 == 0 { MARKER_A } else { MARKER_B };
            for (channel, sample) in chunk.chunks_exact(3).enumerate() {
                let word = i32::from_le_bytes([sample[0], sample[1], sample[2], 0]) << 8 >> 8;
                let (marker, payload) = split_word(word);
                assert_eq!(marker, expected, "frame {frame} channel {channel}");
                channels[channel].extend_from_slice(&payload.to_be_bytes());
            }
            *frame += 1;
        }
        channels
    }

    #[test]
    fn dsd_reaches_the_device_buffer_bit_for_bit() {
        let (payloads, expected) = payloads_of(dsf_file(1, (BLOCK * 4 * 8) as u64, 4));
        let (mut context, state) = context(&payloads, 2);

        // An odd buffer length makes every render cross ring and block boundaries.
        let mut decoded = vec![Vec::new(); 2];
        let mut frame = 0;
        for _ in 0..12 {
            let mut buffer = vec![0_u8; 3 * 2 * 7];
            context.fill(&mut buffer, 2);
            for (channel, bytes) in decode(&buffer, 2, &mut frame).into_iter().enumerate() {
                decoded[channel].extend_from_slice(&bytes);
            }
        }

        for channel in 0..2 {
            let length = expected[channel].len();
            assert_eq!(decoded[channel][..length], expected[channel][..]);
        }
        assert_eq!(
            state.frames_played.load(Ordering::Relaxed),
            payloads.len() as u64 / 2
        );
    }

    #[test]
    fn dop_callback_preserves_joined_payload_and_marker_phase() {
        let dir = crate::test_dir::tempdir().unwrap();
        let (tracks, expected) = crate::sequence::tests::joined_fixture(dir.path());
        let run = crate::sequence::Sequence::new(&tracks, 0, crate::engine::Repeat::Off);
        let mut src = run.source(16).unwrap();
        let mut payloads = Vec::new();
        while src.read(&mut payloads).unwrap() > 0 {}
        let (mut ctx, state) = context(&payloads, 2);
        let mut frame = 0;
        let mut decoded = [Vec::new(), Vec::new()];
        let frames = payloads.len() / 2;
        while frame < frames {
            let mut buf = vec![0; (frames - frame).min(13) * 6];
            ctx.fill(&mut buf, 2);
            for (dest, part) in decoded.iter_mut().zip(decode(&buf, 2, &mut frame)) {
                for b in part {
                    dest.extend((0..8).rev().map(|i| (b >> i) & 1));
                }
            }
        }
        assert_eq!(decoded, expected);
        assert_eq!(state.underrun_frames.load(Ordering::Relaxed), 0);
        state.eof.store(true, Ordering::Relaxed);
        ctx.fill(&mut [0; 18], 2);
        assert_eq!(state.underrun_frames.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn an_empty_queue_renders_dsd_silence_instead_of_pcm_zero() {
        let (mut context, state) = context(&[], 2);
        let mut buffer = vec![0_u8; 3 * 2 * 4];

        context.fill(&mut buffer, 2);

        let mut frame = 0;
        for channel in decode(&buffer, 2, &mut frame) {
            assert_eq!(channel, vec![0x69; 8]);
        }
        assert_eq!(state.underrun_frames.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn layout_fault_latches_without_consuming_or_changing_marker_phase() {
        for (channels, bytes) in [(1, 6), (0, 6), (2, 7), (4, 12)] {
            let (mut io, state) = context(&[0x1111, 0x2222, 0x3333, 0x4444], 2);
            let mut buffer = vec![0xff; bytes];
            io.fill(&mut buffer, channels);
            assert!(state.layout_failed.load(Ordering::Acquire));
            assert_eq!(buffer, vec![0; bytes]);
            io.fill(&mut [0; 12], 2);
            assert_eq!(io.consumer.slots(), 4);
            assert_eq!(state.frames_played.load(Ordering::Relaxed), 0);
            assert_eq!(io.marker.next(), MARKER_A);
        }
    }

    #[test]
    fn channels_beyond_the_file_get_dsd_silence() {
        let (payloads, _) = payloads_of(dsf_file(8, (BLOCK * 8) as u64, 1));
        let (mut context, _) = context(&payloads, 4);
        let mut buffer = vec![0_u8; 3 * 4 * 4];

        context.fill(&mut buffer, 4);

        let mut frame = 0;
        let decoded = decode(&buffer, 4, &mut frame);
        assert_eq!(decoded[2], SILENCE_PAYLOAD.to_be_bytes().repeat(4));
        assert_eq!(decoded[3], decoded[2]);
    }

    #[test]
    fn pausing_holds_the_queue_and_keeps_the_dac_fed_with_dsd_silence() {
        let (payloads, _) = payloads_of(dsf_file(8, (BLOCK * 8) as u64, 1));
        let queued = payloads.len();
        let (mut context, state) = context(&payloads, 2);
        state.paused.store(true, Ordering::Relaxed);
        let mut buffer = vec![0_u8; 3 * 2 * 4];

        context.fill(&mut buffer, 2);

        let mut frame = 0;
        assert_eq!(decode(&buffer, 2, &mut frame)[0], vec![0x69; 8]);
        assert_eq!(state.frames_played.load(Ordering::Relaxed), 0);
        // A pause is not a dropout, and nothing is consumed, so resuming loses no audio.
        assert_eq!(state.underrun_frames.load(Ordering::Relaxed), 0);
        assert_eq!(context.consumer.slots(), queued);

        state.paused.store(false, Ordering::Relaxed);
        context.fill(&mut buffer, 2);
        assert_eq!(state.frames_played.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn a_dead_callback_causes_seek_to_fail_before_stale_samples_can_resume() {
        let state = PlaybackState::default();
        assert!(
            state
                .drop_queued()
                .unwrap_err()
                .to_string()
                .contains("callback stopped")
        );
        assert!(!state.flush.load(Ordering::Relaxed));
    }

    #[test]
    fn the_silence_flag_stops_the_queue_from_draining() {
        let (payloads, _) = payloads_of(dsf_file(8, (BLOCK * 8) as u64, 1));
        let (mut context, state) = context(&payloads, 2);
        state.silence.store(true, Ordering::Relaxed);
        let mut buffer = vec![0_u8; 3 * 2 * 4];

        context.fill(&mut buffer, 2);

        let mut frame = 0;
        assert_eq!(decode(&buffer, 2, &mut frame)[0], vec![0x69; 8]);
        assert_eq!(state.frames_played.load(Ordering::Relaxed), 0);
        assert_eq!(state.underrun_frames.load(Ordering::Relaxed), 0);
    }
}
