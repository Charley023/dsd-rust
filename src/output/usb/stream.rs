//! The isochronous engine that feeds native DSD to a held DAC.
//!
//! Everything here runs on one thread that owns a CFRunLoop: IOKit delivers transfer
//! completions to it, and each completion refills its slot and resubmits. Sizing comes from
//! the DAC's own feedback endpoint, because an asynchronous endpoint runs on the DAC's clock
//! and not the host's -- open loop drifts.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rtrb::Consumer;
use tracing::debug;

use super::trace::{NONE, Trace};
use crate::dsd::DSD_SILENCE_BYTE;
use crate::output::stream::PlaybackState;
use crate::output::usb::device::Held;
use crate::output::usb::sys;

/// Microframes per transfer: 4 ms of audio.
const UFRAMES_PER_XFER: usize = 32;
/// Keep a quarter second queued across delayed callbacks and slow USB writes.
pub(super) const NUM_SLOTS: usize = 64;
/// High-speed USB divides each 1 ms bus frame into 8 microframes.
const UFRAMES_PER_MS: u64 = 8;
const TRANSFER_MS: u64 = UFRAMES_PER_XFER as u64 / UFRAMES_PER_MS;
pub(super) const WINDOW_MS: u64 = NUM_SLOTS as u64 * TRANSFER_MS;
/// Fill the entire initial schedule plus two transfers for the reader to refill.
pub(super) const PREFILL_MS: u64 = WINDOW_MS + 2 * TRANSFER_MS;
/// Schedule the first transfer this many bus frames ahead of now.
const START_LEAD: u64 = 10;

/// Feedback outside this band is a decoding error, not a real clock, and is ignored.
const MIN_RATIO: f64 = 0.95;
const MAX_RATIO: f64 = 1.05;

/// Retries before a chain is declared dead rather than merely late.
const SUBMIT_ATTEMPTS: usize = 3;
/// How long to wait for aborted transfers to come back before giving up on freeing their
/// buffers. Taking the endpoint down returns them within a few milliseconds, so reaching
/// this means the device has gone away mid-teardown.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

macro_rules! call {
    ($iface:expr, $method:ident $(, $arg:expr)* $(,)?) => {{
        let method = (**$iface)
            .$method
            .expect(concat!("IOKit vtable provides ", stringify!($method)));
        method($iface.cast::<c_void>() $(, $arg)*)
    }};
}

fn succeeded(result: sys::IOReturn) -> bool {
    result == sys::kIOReturnSuccess as sys::IOReturn
}

/// A transfer is late rather than broken when the bus has already passed its frame.
fn tolerable(result: sys::IOReturn) -> bool {
    succeeded(result) || result == sys::kIOReturnUnderrun as sys::IOReturn
}

/// One transfer's data buffer and frame list, both allocated by IOKit for DMA.
struct Slot {
    audio_frames: u64,
    data: *mut c_void,
    frames: *mut sys::IOUSBLowLatencyIsocFrame,
}

/// Identifies which slot a completion belongs to. IOKit hands this back as the refcon.
struct Token {
    engine: *mut Engine,
    slot: usize,
}

struct Engine {
    trace: Trace,
    /// `None` once the DAC has been handed back to the caller of `run`.
    held: Option<Held>,
    /// The interface every transfer goes through, cached so the hot path does not reach
    /// through `held` -- which an engine that outlives its own run has already given up.
    streaming: *mut *mut sys::IOUSBInterfaceInterface500,
    out_pipe: u8,
    feedback_pipe: Option<u8>,
    slots: Vec<Slot>,
    feedback: Option<Slot>,
    next_frame: u64,
    feedback_frame: u64,
    /// Samples per microframe the DAC is currently asking for.
    samples: f64,
    nominal: f64,
    /// Fractional carry, so a non-integer rate averages out exactly.
    carry: f64,
    frame_bytes: usize,
    consumer: Consumer<u8>,
    state: Arc<PlaybackState>,
    stop: Arc<AtomicBool>,
    running: bool,
    last_output: Instant,
    last_output_gap: Duration,
    last_feedback: Option<Instant>,
    max_packet: usize,
    failure: Arc<Mutex<Option<String>>>,
    feedback_updates: u64,
    feedback_rejections: u64,
    /// Transfers IOKit has taken and not yet completed. Their buffers and this engine have
    /// to outlive every one of them, so nothing is freed while this is above zero.
    ///
    /// Atomic because the completions reach it through the raw pointer in their token: a
    /// plain field read behind `&mut self` is one the compiler may hoist out of a loop,
    /// which is exactly what the drain below does.
    in_flight: AtomicUsize,
}

fn usb_error(stage: &str, code: sys::IOReturn) -> String {
    if code == sys::kIOReturnIsoTooOld {
        return format!(
            "Missed USB deadline during {stage} (IOReturn 0x{code:08x}). Resume or restart playback."
        );
    }
    let reason = match code as u32 {
        0xe00002c0 | 0xe00002d7 | 0xe00002d9 => "DAC disconnected or offline",
        _ if code == sys::kIOReturnUnderrun => "USB underrun",
        _ => "USB transfer failure",
    };
    format!("{reason} during {stage} (IOReturn 0x{code:08x}); press Play to retry")
}

/// A rejected write can only be retried at its original frame. An expired
/// frame cannot become valid again, and moving audio forward would leave a gap.
fn schedule_output(
    frame: u64,
    mut submit: impl FnMut(u64) -> sys::IOReturn,
) -> Result<u64, sys::IOReturn> {
    let mut result = submit(frame);
    for _ in 1..SUBMIT_ATTEMPTS {
        if succeeded(result) || result == sys::kIOReturnIsoTooOld {
            break;
        }
        result = submit(frame);
    }
    if succeeded(result) {
        Ok(frame + TRANSFER_MS)
    } else {
        Err(result)
    }
}

/// There is only one outstanding clock read. By the time its callback runs
/// the next nominal frame may have passed. Feedback contains no audio payload.
fn feedback_start(planned: u64, now: u64) -> u64 {
    if planned <= now + 2 {
        now + START_LEAD / 2
    } else {
        planned
    }
}

fn check_packet(status: sys::IOReturn, actual: u16, requested: u16) -> Result<()> {
    if !succeeded(status) {
        bail!("{}", usb_error("output microframe", status));
    }
    if actual != requested {
        bail!("short USB output microframe: {actual} of {requested} bytes");
    }
    Ok(())
}

fn watchdog(now: Instant, output: Instant, feedback: Option<Instant>) -> Option<&'static str> {
    let timeout = Duration::from_secs(2);
    if now.duration_since(output) >= timeout {
        return Some(
            "native USB completions stopped; check the DAC connection and press Play to retry",
        );
    }
    if feedback.is_some_and(|last| now.duration_since(last) >= timeout) {
        return Some(
            "native USB clock feedback stopped; check the DAC connection and press Play to retry",
        );
    }
    None
}

impl Engine {
    fn fail(&mut self, reason: String) {
        if self.running && !self.stop.load(Ordering::Relaxed) {
            *self.failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
        }
        self.running = false;
    }

    /// Copy queued DSD into one microframe, padding with DSD silence rather than zero so an
    /// underrun never drops the DAC out of lock.
    fn fill(&mut self, dst: &mut [u8]) -> u64 {
        if self.state.flush.load(Ordering::Acquire) {
            let queued = self.consumer.slots();
            if let Ok(stale) = self.consumer.read_chunk(queued) {
                stale.commit_all();
            }
            for slot in &mut self.slots {
                slot.audio_frames = 0;
            }
            self.state.flush.store(false, Ordering::Release);
        }

        let held = self.state.silence.load(Ordering::Relaxed)
            || self.state.paused.load(Ordering::Relaxed)
            || self.state.seeking.load(Ordering::Relaxed);
        if held {
            dst.fill(DSD_SILENCE_BYTE);
            return 0;
        }

        let want = dst.len();
        let available = self.consumer.slots().min(want);
        let mut written = 0;
        if available > 0
            && let Ok(chunk) = self.consumer.read_chunk(available)
        {
            let (head, tail) = chunk.as_slices();
            dst[..head.len()].copy_from_slice(head);
            dst[head.len()..head.len() + tail.len()].copy_from_slice(tail);
            written = head.len() + tail.len();
            chunk.commit_all();
        }
        if written < want {
            dst[written..].fill(DSD_SILENCE_BYTE);
            let short = if self.state.eof.load(Ordering::Relaxed) {
                0
            } else {
                (want - written) / self.frame_bytes
            };
            self.state
                .underrun_frames
                .fetch_add(short as u64, Ordering::Relaxed);
        }
        (written / self.frame_bytes) as u64
    }

    /// Size every microframe of one transfer and hand it to IOKit.
    fn submit(&mut self, slot: usize) {
        self.trace.mark(
            "prepare",
            slot,
            self.next_frame,
            self.consumer.slots() as u64,
            0,
        );
        let data = self.slots[slot].data.cast::<u8>();
        let frames = self.slots[slot].frames;
        let mut offset = 0;
        self.slots[slot].audio_frames = 0;

        for index in 0..UFRAMES_PER_XFER {
            self.carry += self.samples;
            let count = self.carry as usize;
            self.carry -= count as f64;
            let bytes = count * self.frame_bytes;
            if bytes > self.max_packet {
                self.fail(format!(
                    "feedback requested {bytes} bytes; endpoint maximum is {}",
                    self.max_packet
                ));
                return;
            }

            // SAFETY: `data` is an IOKit buffer of UFRAMES_PER_XFER * max_packet bytes, and
            // `bytes` never exceeds max_packet for a rate the endpoint advertised.
            let slice = unsafe { std::slice::from_raw_parts_mut(data.add(offset), bytes) };
            let played = self.fill(slice);
            self.slots[slot].audio_frames += played;

            // SAFETY: `frames` has UFRAMES_PER_XFER entries.
            unsafe {
                let frame = frames.add(index);
                (*frame).frStatus = -1;
                (*frame).frReqCount = u16::try_from(bytes).unwrap_or(u16::MAX);
                (*frame).frActCount = 0;
            }
            offset += bytes;
        }

        self.state.native_ring_frames.store(
            (self.consumer.slots() / self.frame_bytes) as u64,
            Ordering::Relaxed,
        );
        // The optional interrupt timestamp is output-only. Clear the final
        // descriptor while the slot is ours so an absent timestamp stays zero.
        // SAFETY: this slot is writable until the first successful submission.
        unsafe {
            (*frames.add(UFRAMES_PER_XFER - 1)).frTimeStamp = sys::AbsoluteTime::default();
        }
        self.trace.mark(
            "fill",
            slot,
            self.next_frame,
            self.slots[slot].audio_frames,
            0,
        );
        let token = Box::into_raw(Box::new(Token {
            engine: ptr::from_mut(self),
            slot,
        }));
        let scheduled = schedule_output(self.next_frame, |frame| {
            self.trace.mark("write_begin", slot, frame, 0, 0);
            // SAFETY: the interface is held open and the buffers outlive the transfer.
            let result = unsafe {
                call!(
                    self.streaming,
                    LowLatencyWriteIsochPipeAsync,
                    self.out_pipe,
                    self.slots[slot].data,
                    frame,
                    UFRAMES_PER_XFER as u32,
                    0,
                    self.slots[slot].frames,
                    Some(on_complete),
                    token.cast::<c_void>(),
                )
            };
            self.trace.write(slot, frame, result);
            result
        });
        match scheduled {
            Ok(next) => {
                self.next_frame = next;
                self.in_flight.fetch_add(1, Ordering::Relaxed);
            }
            Err(code) => {
                // SAFETY: no callback will fire for a transfer that never started.
                drop(unsafe { Box::from_raw(token) });
                self.fail(usb_error("output scheduling", code));
            }
        }
    }

    fn on_complete(&mut self, slot: usize, result: sys::IOReturn) {
        self.transfer_returned();
        if !self.running || self.stop.load(Ordering::Relaxed) {
            return;
        }
        // SAFETY: completion returns the descriptor to this thread. Its
        // timestamp was initialized before submission, even on an error.
        let at = unsafe { (*self.slots[slot].frames.add(UFRAMES_PER_XFER - 1)).frTimeStamp };
        self.trace.complete(slot, at, result);
        if !succeeded(result) {
            self.fail(usb_error("output completion", result));
            return;
        }
        for index in 0..UFRAMES_PER_XFER {
            // SAFETY: this slot belongs to the completed transfer until resubmission.
            let packet = unsafe { &*self.slots[slot].frames.add(index) };
            if let Err(error) = check_packet(packet.frStatus, packet.frActCount, packet.frReqCount)
            {
                self.fail(error.to_string());
                return;
            }
        }
        self.state
            .frames_played
            .fetch_add(self.slots[slot].audio_frames, Ordering::Relaxed);
        let now = Instant::now();
        self.last_output_gap = now.duration_since(self.last_output);
        self.last_output = now;
        self.submit(slot);
    }

    /// Read the DAC's requested rate. High-speed feedback is 16.16 samples per microframe.
    fn on_feedback(&mut self, result: sys::IOReturn) {
        self.transfer_returned();
        if !self.running || self.stop.load(Ordering::Relaxed) {
            return;
        }
        self.trace.mark(
            "feedback_callback",
            NONE,
            self.feedback_frame.saturating_sub(TRANSFER_MS),
            self.feedback_updates,
            result,
        );
        if !tolerable(result) {
            self.fail(usb_error("feedback completion", result));
            return;
        }
        if let Some(feedback) = self.feedback.as_ref() {
            for index in 0..UFRAMES_PER_XFER {
                // SAFETY: the frame list and its buffer both have UFRAMES_PER_XFER entries.
                let frame = unsafe { &*feedback.frames.add(index) };
                if !succeeded(frame.frStatus) || frame.frActCount != 4 {
                    continue;
                }
                let raw = unsafe {
                    let bytes = feedback.data.cast::<u8>().add(index * 4);
                    u32::from_le_bytes([*bytes, *bytes.add(1), *bytes.add(2), *bytes.add(3)])
                };
                let samples = f64::from(raw) / 65_536.0;
                let ratio = samples / self.nominal;
                if (MIN_RATIO..=MAX_RATIO).contains(&ratio) {
                    self.last_feedback = Some(Instant::now());
                    self.samples = samples;
                    self.feedback_updates += 1;
                }
            }
        }
        // Always resubmit: a servo that stops silently stops tracking the DAC's clock.
        if self.running && !self.stop.load(Ordering::Relaxed) {
            self.submit_feedback();
        }
    }

    fn prime(&mut self) {
        if self.feedback_pipe.is_some() {
            let Some(start) = self
                .bus_frame()
                .and_then(|frame| frame.checked_add(START_LEAD))
            else {
                self.fail("Cannot read USB bus frame for initial feedback".into());
                return;
            };
            self.feedback_frame = start;
            self.submit_feedback();
            if !self.running {
                return;
            }
        }

        // Even an asynchronous feedback submission can consume the entire
        // startup lead. Anchor audio only after it returns, before slot zero.
        // Never move the timeline once an audio transfer has been submitted.
        let Some(start) = self
            .bus_frame()
            .and_then(|frame| frame.checked_add(START_LEAD))
        else {
            self.fail("Cannot read USB bus frame for initial output".into());
            return;
        };
        self.next_frame = start;
        for slot in 0..NUM_SLOTS {
            if !self.running {
                break;
            }
            self.submit(slot);
        }
    }

    fn submit_feedback(&mut self) {
        let Some(feedback) = self.feedback.as_ref() else {
            return;
        };
        let Some(pipe) = self.feedback_pipe else {
            return;
        };
        let (data, frames) = (feedback.data, feedback.frames);

        for _ in 0..SUBMIT_ATTEMPTS {
            if let Some(now) = self.bus_frame() {
                self.feedback_frame = feedback_start(self.feedback_frame, now);
            }
            for index in 0..UFRAMES_PER_XFER {
                // SAFETY: `frames` has UFRAMES_PER_XFER entries.
                unsafe {
                    let frame = frames.add(index);
                    (*frame).frStatus = -1;
                    (*frame).frReqCount = 4;
                    (*frame).frActCount = 0;
                }
            }
            let token = Box::into_raw(Box::new(Token {
                engine: ptr::from_mut(self),
                slot: 0,
            }));
            self.trace.mark(
                "read_begin",
                NONE,
                self.feedback_frame,
                self.feedback_updates,
                0,
            );
            // SAFETY: as for the output chain.
            let result = unsafe {
                call!(
                    self.streaming,
                    LowLatencyReadIsochPipeAsync,
                    pipe,
                    data,
                    self.feedback_frame,
                    UFRAMES_PER_XFER as u32,
                    0,
                    frames,
                    Some(on_feedback),
                    token.cast::<c_void>(),
                )
            };
            self.trace.mark(
                "read_end",
                NONE,
                self.feedback_frame,
                self.feedback_updates,
                result,
            );
            if succeeded(result) {
                self.feedback_frame += TRANSFER_MS;
                self.in_flight.fetch_add(1, Ordering::Relaxed);
                return;
            }
            // SAFETY: no callback fires for a transfer that never started.
            drop(unsafe { Box::from_raw(token) });
            self.feedback_rejections += 1;
        }
        self.fail("USB feedback endpoint stopped accepting transfers".into());
    }

    fn bus_frame(&mut self) -> Option<u64> {
        self.trace.mark("bus_begin", NONE, self.next_frame, 0, 0);
        let mut frame = 0_u64;
        let mut at = sys::AbsoluteTime::default();
        // SAFETY: the interface is open.
        let result = unsafe {
            call!(
                self.streaming,
                GetBusFrameNumber,
                &raw mut frame,
                &raw mut at
            )
        };
        self.trace.bus(frame, at, result);
        succeeded(result).then_some(frame)
    }

    fn retire_trace(&mut self, failed: bool) {
        if failed {
            // Even if drain timed out, stopped callbacks return before tracing.
            crate::diagnostics::queue_usb_timing(std::mem::take(&mut self.trace));
        }
    }

    fn transfer_returned(&self) {
        if self.in_flight.load(Ordering::Relaxed) > 0 {
            self.in_flight.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Tell IOKit to give back every transfer it is still holding. Each one comes back as an
    /// aborted completion, which is what lets the run loop drain to nothing.
    fn abort_pipes(&self) {
        // SAFETY: the interface is open for the lifetime of `self`.
        unsafe {
            call!(self.streaming, AbortPipe, self.out_pipe);
            if let Some(pipe) = self.feedback_pipe {
                call!(self.streaming, AbortPipe, pipe);
            }
        }
    }

    /// The DAC, taken back out of the engine so a run that has to outlive its own transfers
    /// still hands it to the caller.
    fn take_dac(&mut self) -> Held {
        self.held
            .take()
            .expect("the DAC is taken once, when `run` ends")
    }
}

/// Run the loop until no transfer is outstanding, so nothing completes into buffers that are
/// about to be freed -- or into the next engine, whose allocation may land where this one is.
///
/// Takes the counter rather than the engine: completions write to it through the raw pointer
/// in their token, which a `&mut Engine` parameter would tell the compiler cannot happen.
fn drain(in_flight: &AtomicUsize) -> bool {
    let deadline = Instant::now() + DRAIN_TIMEOUT;
    while in_flight.load(Ordering::Relaxed) > 0 && Instant::now() < deadline {
        // SAFETY: the run loop and its source belong to this thread.
        unsafe {
            sys::CFRunLoopRunInMode(sys::kCFRunLoopDefaultMode, 0.02, 0);
        }
    }
    in_flight.load(Ordering::Relaxed) == 0
}

/// IOKit calls this on the engine thread's run loop when an output transfer completes.
unsafe extern "C" fn on_complete(refcon: *mut c_void, result: sys::IOReturn, _arg: *mut c_void) {
    if refcon.is_null() {
        return;
    }
    // SAFETY: the token was leaked by `submit` and is reclaimed exactly once, here.
    let token = unsafe { Box::from_raw(refcon.cast::<Token>()) };
    // SAFETY: the engine outlives every transfer, because the thread joins them first.
    unsafe { (*token.engine).on_complete(token.slot, result) };
}

unsafe extern "C" fn on_feedback(refcon: *mut c_void, result: sys::IOReturn, _arg: *mut c_void) {
    if refcon.is_null() {
        return;
    }
    // SAFETY: as above.
    let token = unsafe { Box::from_raw(refcon.cast::<Token>()) };
    // SAFETY: as above.
    unsafe { (*token.engine).on_feedback(result) };
}

/// A running native DSD stream. Dropping it stops the engine and hands the DAC back.
pub struct NativeStream {
    failure: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    engine: Option<JoinHandle<Held>>,
}

impl NativeStream {
    /// Configure the DAC, allocate the transfer buffers, and start streaming.
    pub fn start(
        claim: &mut Option<Held>,
        consumer: Consumer<u8>,
        channels: usize,
        dsd_rate: u32,
        state: Arc<PlaybackState>,
    ) -> Result<Self> {
        let held = claim.as_ref().context("native USB claim is missing")?;
        let frame_rate = held.configure(dsd_rate)?;
        let (out_pipe, feedback_pipe) = held.pipes()?;
        let name = held.name.clone();
        let frame_bytes = channels * crate::native::BYTES_PER_SUBSLOT;
        let max_packet = held.native.max_packet as usize;
        let nominal = f64::from(frame_rate) / (UFRAMES_PER_MS as f64 * 1000.0);
        if nominal * frame_bytes as f64 > max_packet as f64 {
            bail!(
                "{name}: {dsd_rate} needs {:.0} bytes per microframe but the endpoint takes \
                 only {max_packet}",
                nominal * frame_bytes as f64
            );
        }

        let stop = Arc::new(AtomicBool::new(false));
        let failure = Arc::new(Mutex::new(None));
        let thread_failure = Arc::clone(&failure);
        let thread_state = Arc::clone(&state);
        let thread_stop = Arc::clone(&stop);
        // Keep the claim on the target through every fallible setup step.
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let engine = thread::Builder::new()
            .name("dsd-usb".to_owned())
            .spawn(move || {
                run(
                    receive.recv().expect("startup owns the native claim"),
                    consumer,
                    thread_state,
                    thread_failure,
                    thread_stop,
                    out_pipe,
                    feedback_pipe,
                    frame_bytes,
                    nominal,
                    max_packet,
                )
            })?;
        if let Err(error) = send.send(claim.take().expect("checked above")) {
            *claim = Some(error.0);
            bail!("native USB worker exited before setup");
        }

        Ok(Self {
            failure,
            stop,
            engine: Some(engine),
        })
    }

    /// False once the engine thread has ended, whether it was asked to or gave up on its own.
    pub fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_running(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| !engine.is_finished())
    }

    /// Stop the engine and take the DAC back, still claimed, so the next track does not have
    /// to race `usbaudiod` for it again. `None` once it has already been taken.
    pub fn stop(&mut self) -> Option<Held> {
        self.stop.store(true, Ordering::Relaxed);
        self.engine.take()?.join().ok()
    }
}

impl Drop for NativeStream {
    fn drop(&mut self) {
        // Nobody asked for the DAC, so dropping it here hands it back to `usbaudiod`.
        drop(self.stop());
    }
}

fn request_usb_qos() -> i32 {
    // SAFETY: this affects only the calling thread. The relative priority is
    // the default for this class. The thread exits when its native stream ends.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INITIATED, 0) }
}

/// The engine thread: owns the run loop and the buffers, and holds the DAC until it returns
/// it to whoever stopped the stream.
#[allow(clippy::too_many_arguments)]
fn run(
    held: Held,
    consumer: Consumer<u8>,
    state: Arc<PlaybackState>,
    failure: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    out_pipe: u8,
    feedback_pipe: Option<u8>,
    frame_bytes: usize,
    nominal: f64,
    max_packet: usize,
) -> Held {
    let qos_error = request_usb_qos();
    if qos_error != 0 {
        tracing::warn!("Could not set native USB thread QoS (error {qos_error})");
    }
    let streaming = held.streaming();
    let mut engine = Box::new(Engine {
        trace: Trace::new((nominal * 8000.0) as u64),
        held: Some(held),
        streaming,
        out_pipe,
        feedback_pipe,
        slots: Vec::with_capacity(NUM_SLOTS),
        feedback: None,
        next_frame: 0,
        feedback_frame: 0,
        samples: nominal,
        nominal,
        carry: 0.0,
        frame_bytes,
        consumer,
        state,
        stop: Arc::clone(&stop),
        running: true,
        max_packet,
        last_output: Instant::now(),
        last_output_gap: Duration::ZERO,
        last_feedback: feedback_pipe.map(|_| Instant::now()),
        failure,
        feedback_updates: 0,
        feedback_rejections: 0,
        in_flight: AtomicUsize::new(0),
    });

    // SAFETY: every allocation below is destroyed before this function returns.
    unsafe {
        for _ in 0..NUM_SLOTS {
            let Some(slot) = create_slot(streaming, UFRAMES_PER_XFER * max_packet, false) else {
                engine.fail("cannot allocate native USB transfer buffers".into());
                destroy_slots(streaming, &mut engine);
                return engine.take_dac();
            };
            engine.slots.push(slot);
        }
        if feedback_pipe.is_some() {
            engine.feedback = create_slot(streaming, UFRAMES_PER_XFER * 4, true);
            if engine.feedback.is_none() {
                engine.fail("cannot allocate native USB feedback buffer".into());
                destroy_slots(streaming, &mut engine);
                return engine.take_dac();
            }
        }

        let mut source: sys::CFRunLoopSourceRef = ptr::null_mut();
        if !succeeded(call!(
            streaming,
            CreateInterfaceAsyncEventSource,
            &raw mut source
        )) {
            engine.fail("cannot create native USB completion source".into());
            destroy_slots(streaming, &mut engine);
            return engine.take_dac();
        }
        sys::CFRunLoopAddSource(
            sys::CFRunLoopGetCurrent(),
            source,
            sys::kCFRunLoopDefaultMode,
        );

        engine.prime();

        while engine.running && !stop.load(Ordering::Relaxed) {
            sys::CFRunLoopRunInMode(sys::kCFRunLoopDefaultMode, 0.05, 1);
            if let Some(reason) = watchdog(Instant::now(), engine.last_output, engine.last_feedback)
            {
                engine.fail(reason.into());
            }
        }
        if !engine.running && !stop.load(Ordering::Relaxed) {
            // Capture timing after leaving the callback, before resetting the interface.
            let observed = engine.bus_frame();
            engine.trace.anchor();
            tracing::warn!(
                "USB next_output_frame={} bus_frame={:?} last_completion_gap_us={} window_ms={} feedback_rejections={} feedback_updates={}",
                engine.next_frame,
                observed,
                engine.last_output_gap.as_micros(),
                WINDOW_MS,
                engine.feedback_rejections,
                engine.feedback_updates
            );
        }
        let failed = !engine.running
            && engine
                .failure
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some();
        engine.running = false;
        // Take back every transfer still on the wire and let its completion land. Freeing
        // the buffers or this engine with one outstanding hands IOKit a pointer into memory
        // the next track is about to allocate, and the aborted completion then stops it dead.
        //
        // Aborting the pipes is not enough on its own: a low latency isochronous transfer
        // sits on IOKit's queue until the endpoint goes away, so the alternate setting is
        // dropped here rather than after the drain.
        engine.abort_pipes();
        if let Some(held) = &engine.held {
            held.reset();
        }
        let drained = drain(&engine.in_flight);

        sys::CFRunLoopRemoveSource(
            sys::CFRunLoopGetCurrent(),
            source,
            sys::kCFRunLoopDefaultMode,
        );
        sys::CFRelease(source.cast());
        engine.retire_trace(failed);
        debug!(
            "native DSD engine stopped after {} feedback updates",
            engine.feedback_updates
        );
        if drained {
            destroy_slots(streaming, &mut engine);
        } else {
            // Leaking a few hundred kilobytes beats freeing a buffer IOKit still owns.
            debug!(
                "native DSD: {} transfers never came back; leaving their buffers allocated",
                engine.in_flight.load(Ordering::Relaxed)
            );
            engine.slots.clear();
            engine.feedback = None;
            // A completion still to come carries a pointer to this engine, so it has to
            // outlive the transfer. Give the DAC back and leave the rest allocated.
            let held = engine.take_dac();
            Box::leak(engine);
            thread::sleep(Duration::from_millis(1));
            return held;
        }
    }
    thread::sleep(Duration::from_millis(1));
    engine.take_dac()
}

unsafe fn create_slot(
    streaming: *mut *mut sys::IOUSBInterfaceInterface500,
    bytes: usize,
    read: bool,
) -> Option<Slot> {
    let kind = if read {
        sys::USBLowLatencyBufferType_kUSBLowLatencyReadBuffer
    } else {
        sys::USBLowLatencyBufferType_kUSBLowLatencyWriteBuffer
    };
    let mut data: *mut c_void = ptr::null_mut();
    let mut frames: *mut c_void = ptr::null_mut();
    // SAFETY: the caller destroys both buffers.
    unsafe {
        if !succeeded(call!(
            streaming,
            LowLatencyCreateBuffer,
            &raw mut data,
            bytes as sys::IOByteCount,
            kind
        )) {
            return None;
        }
        let frame_bytes = UFRAMES_PER_XFER * size_of::<sys::IOUSBLowLatencyIsocFrame>();
        if !succeeded(call!(
            streaming,
            LowLatencyCreateBuffer,
            &raw mut frames,
            frame_bytes as sys::IOByteCount,
            sys::USBLowLatencyBufferType_kUSBLowLatencyFrameListBuffer
        )) {
            call!(streaming, LowLatencyDestroyBuffer, data);
            return None;
        }
        Some(Slot {
            audio_frames: 0,
            data,
            frames: frames.cast::<sys::IOUSBLowLatencyIsocFrame>(),
        })
    }
}

unsafe fn destroy_slots(streaming: *mut *mut sys::IOUSBInterfaceInterface500, engine: &mut Engine) {
    // SAFETY: no transfer is in flight by the time this runs.
    unsafe {
        for slot in engine.slots.drain(..).chain(engine.feedback.take()) {
            call!(streaming, LowLatencyDestroyBuffer, slot.data);
            call!(
                streaming,
                LowLatencyDestroyBuffer,
                slot.frames.cast::<c_void>()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_worker_can_request_user_initiated_qos() {
        assert_eq!(thread::spawn(request_usb_qos).join().unwrap(), 0);
    }

    #[test]
    fn display_wake_gap_keeps_consecutive_audio_slots_ahead_of_the_bus() {
        // The RU7 report measured 89,713 us between callbacks. At the previous
        // 48 ms depth the next requested frame was already 41 ms in the past.
        let gap_us = 89_713;
        let previous = 7_709_382 - 48;
        let bus = previous + gap_us / 1000;
        assert_eq!(bus, 7_709_423);
        let mut sent = Vec::new();
        let mut next = previous;
        for _ in 0..NUM_SLOTS {
            next = schedule_output(next, |frame| {
                sent.push(frame);
                0
            })
            .unwrap();
        }
        // Refill every completed slot on the delayed run loop. Allow another
        // millisecond per callback while catching up, without changing frames.
        for i in 0..gap_us / (TRANSFER_MS * 1000) {
            next = schedule_output(next, |frame| {
                if frame <= bus + i {
                    return sys::kIOReturnIsoTooOld;
                }
                sent.push(frame);
                0
            })
            .expect("audio transfer expired during the measured wake delay");
        }
        assert_eq!(sent.len(), NUM_SLOTS + 22);
        assert!(sent.windows(2).all(|pair| pair[1] == pair[0] + 4));
    }

    #[test]
    fn late_feedback_moves_ahead_without_moving_the_audio_timeline() {
        let mut audio = 1000;
        let mut feedback = audio;
        let mut sent = Vec::new();
        for slot in 0..NUM_SLOTS {
            audio = schedule_output(audio, |frame| {
                sent.push(frame);
                0
            })
            .unwrap();
            assert_eq!(audio, 1000 + (slot as u64 + 1) * 4);
        }
        // The callback arrives after the old 32 ms window has passed.
        let now = 1036;
        feedback = feedback_start(feedback + TRANSFER_MS, now);
        assert!(feedback > now);
        assert_eq!(feedback_start(feedback, now), feedback);
        assert!(audio > now);
        schedule_output(audio, |frame| {
            sent.push(frame);
            0
        })
        .unwrap();
        assert!(sent.windows(2).all(|pair| pair[1] == pair[0] + 4));
    }

    #[test]
    fn expired_output_fails_once_without_rescheduling_the_payload() {
        let mut attempts = Vec::new();
        let error = schedule_output(1234, |frame| {
            attempts.push(frame);
            0xe00002ee_u32 as i32
        })
        .unwrap_err();
        assert_eq!(attempts, [1234]);
        let message = usb_error("output scheduling", error);
        assert!(message.contains("Missed USB deadline") && message.contains("0xe00002ee"));
        assert!(message.contains("Resume"));
    }

    #[test]
    fn transient_rejection_retries_only_at_the_same_frame() {
        let mut attempts = Vec::new();
        let next = schedule_output(120, |frame| {
            attempts.push(frame);
            if attempts.len() == 1 { -1 } else { 0 }
        })
        .unwrap();
        assert_eq!(attempts, [120, 120]);
        assert_eq!(next, 124);
    }

    #[test]
    fn healthy_output_does_not_mask_a_stalled_explicit_feedback_endpoint() {
        let start = Instant::now();
        let now = start + Duration::from_secs(2);
        assert!(
            watchdog(now, now, Some(start))
                .unwrap()
                .contains("clock feedback")
        );
        assert!(watchdog(now, now, Some(now)).is_none());
        assert!(watchdog(now, now, None).is_none());
    }

    #[test]
    fn a_short_or_failed_usb_packet_is_never_acknowledged_as_played() {
        assert!(check_packet(0, 352, 352).is_ok());
        assert!(
            check_packet(0, 344, 352)
                .unwrap_err()
                .to_string()
                .contains("short")
        );
        assert!(
            check_packet(sys::kIOReturnUnderrun, 352, 352)
                .unwrap_err()
                .to_string()
                .contains("underrun")
        );
        assert!(
            check_packet(0xe00002c0_u32 as i32, 0, 352)
                .unwrap_err()
                .to_string()
                .contains("disconnected")
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/usb-deadline/replay.rs"]
mod offline_deadline;
