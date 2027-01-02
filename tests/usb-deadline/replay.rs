// Native USB timing and scheduling tests for the integrated engine.
// The real callback, packet checks, fill and submit use an in-memory vtable.
// No DAC, run loop, thread priority or actual USB driver is involved.
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

const TARGET: u64 = 45_287_694;
const SAMPLE: u64 = 45_287_745;
const LAST_GAP_US: i64 = 66_804;
// Approximate separation of the kernel error and helper warning. This is
// a model input, since neither log timestamps the exact bus-frame read.
const REPORT_LAG_US: i64 = 2_000;
const FIRST_BUS: u64 = 53_505_660;
const MAX_BYTES: usize = 1024;

#[derive(Default)]
struct Bus {
    now_us: i64, // relative to the start of the rejected transfer
    evaluation_delay_us: i64,
    startup_reject: Option<u64>,
    feedback_delay_us: Option<i64>,
    feedback_starts: Vec<u64>,
    clock_reads: usize,
    fail_clock_read: Option<usize>,
    reject_feedback: bool,
    feedback_word: Option<u32>,
    attempts: Vec<(u64, i64)>,
    accepted: VecDeque<(*mut c_void, sys::IOAsyncCallback1)>,
}
thread_local! {static BUS:RefCell<Bus>=RefCell::default();}

unsafe extern "C" fn sample_bus(
    _: *mut c_void,
    frame: *mut u64,
    at: *mut sys::AbsoluteTime,
) -> sys::IOReturn {
    if BUS.with_borrow_mut(|b| {
        b.clock_reads += 1;
        b.fail_clock_read == Some(b.clock_reads)
    }) {
        return -1;
    }
    // SAFETY: Engine::bus_frame passes writable output variables.
    unsafe {
        *frame = BUS.with_borrow(|b| {
            if b.feedback_delay_us.is_some() {
                FIRST_BUS + b.now_us as u64 / 1000
            } else {
                b.startup_reject.map_or(SAMPLE, |f| f - 14)
            }
        });
        *at = sys::AbsoluteTime { hi: 0, lo: 123 };
    }
    0
}

unsafe extern "C" fn read_feedback(
    _: *mut c_void,
    _: u8,
    data: *mut c_void,
    frame: u64,
    _: u32,
    _: u32,
    packets: *mut sys::IOUSBLowLatencyIsocFrame,
    callback: sys::IOAsyncCallback1,
    token: *mut c_void,
) -> sys::IOReturn {
    BUS.with_borrow_mut(|b| {
        b.feedback_starts.push(frame);
        b.now_us += b.feedback_delay_us.unwrap_or_default();
        if b.reject_feedback {
            return -1;
        }
        if let Some(word) = b.feedback_word {
            // SAFETY: the simulated pipe owns a four-byte buffer per frame
            // and the frame list until the queued callback returns it.
            unsafe {
                data.cast::<[u8; 4]>().write(word.to_le_bytes());
                (*packets).frStatus = 0;
                (*packets).frActCount = 4;
            }
        }
        b.accepted.push_back((token, callback));
        0
    })
}

unsafe extern "C" fn write(
    _interface: *mut c_void,
    _pipe: u8,
    _data: *mut c_void,
    frame: u64,
    count: u32,
    _frequency: u32,
    packets: *mut sys::IOUSBLowLatencyIsocFrame,
    callback: sys::IOAsyncCallback1,
    token: *mut c_void,
) -> sys::IOReturn {
    BUS.with_borrow_mut(|bus| {
        // Delay the controller's evaluation independently of callback delivery.
        if frame == TARGET {
            bus.now_us += bus.evaluation_delay_us;
        }
        let lead = if bus.feedback_delay_us.is_some() {
            (frame as i64 - FIRST_BUS as i64) * 1000 - bus.now_us
        } else if let Some(rejected) = bus.startup_reject {
            (frame as i64 - (rejected - 14) as i64) * 1000
        } else {
            (frame as i64 - TARGET as i64) * 1000 - bus.now_us
        };
        bus.attempts.push((frame, lead));
        // A deliberately simple model. Real controllers can require more lead.
        if lead <= 0 || bus.startup_reject == Some(frame) {
            return sys::kIOReturnIsoTooOld;
        }
        // SAFETY: each fake slot has count descriptors, kept until teardown.
        for packet in unsafe { std::slice::from_raw_parts_mut(packets, count as usize) } {
            packet.frStatus = 0;
            packet.frActCount = packet.frReqCount;
        }
        bus.accepted.push_back((token, callback));
        0
    })
}

fn callback(time_us: i64) {
    let (token, cb) = BUS.with_borrow_mut(|bus| {
        bus.now_us = time_us;
        bus.accepted.pop_front().unwrap()
    });
    // SAFETY: consume each accepted token exactly once, after submit returns.
    unsafe { cb.unwrap()(token, 0, ptr::null_mut()) };
}

fn with_engine<T>(rate: usize, fill: bool, test: impl FnOnce(&mut Engine) -> T) -> T {
    let mut table = sys::IOUSBInterfaceInterface500 {
        LowLatencyWriteIsochPipeAsync: Some(write),
        LowLatencyReadIsochPipeAsync: Some(read_feedback),
        GetBusFrameNumber: Some(sample_bus),
        ..Default::default()
    };
    let mut interface = ptr::from_mut(&mut table);
    let mut buffers = vec![[0u8; MAX_BYTES * UFRAMES_PER_XFER]; NUM_SLOTS];
    let mut packets = vec![[sys::IOUSBLowLatencyIsocFrame::default(); UFRAMES_PER_XFER]; NUM_SLOTS];
    let slots = buffers
        .iter_mut()
        .zip(&mut packets)
        .map(|(data, frames)| Slot {
            audio_frames: 0,
            data: data.as_mut_ptr().cast(),
            frames: frames.as_mut_ptr(),
        })
        .collect();
    let capacity = rate / 2 * 8;
    let (mut producer, consumer) = rtrb::RingBuffer::new(capacity);
    if fill {
        producer
            .write_chunk_uninit(capacity)
            .unwrap()
            .fill_from_iter(std::iter::repeat_n(0x69, capacity));
    }
    let nominal = rate as f64 / 8000.;
    let mut engine = Box::new(Engine {
        trace: Trace::new(rate as u64),
        held: None,
        streaming: ptr::from_mut(&mut interface),
        out_pipe: 1,
        feedback_pipe: None,
        slots,
        feedback: None,
        next_frame: TARGET - 132,
        feedback_frame: 0,
        samples: nominal,
        nominal,
        carry: 0.,
        frame_bytes: 8,
        consumer,
        state: Arc::default(),
        stop: Arc::default(),
        running: true,
        last_output: Instant::now(),
        last_output_gap: Duration::ZERO,
        last_feedback: None,
        max_packet: MAX_BYTES,
        failure: Arc::default(),
        feedback_updates: 0,
        feedback_rejections: 0,
        in_flight: AtomicUsize::new(0),
    });
    test(&mut engine)
}

#[test]
fn startup_rejection_retains_positive_lead_and_no_completions() {
    // Inject a rejection on the second write as one possible history.
    // The installed app did not log the slot or the cause of the rejection.
    BUS.set(Bus {
        startup_reject: Some(47_995_030),
        ..Default::default()
    });
    with_engine(705600, true, |engine| {
        engine.next_frame = engine.bus_frame().unwrap() + START_LEAD;
        engine.submit(0);
        assert!(engine.running);
        engine.submit(1);
        assert!(!engine.running);
        let frame = engine.bus_frame().unwrap();
        assert_eq!(engine.next_frame - frame, 14);
        let mut text = String::new();
        engine.trace.append(&mut text);
        assert!(text.contains("write_end 0 47995026 0 0x00000000 1"));
        assert!(text.contains("write_end 1 47995030 0 0xe00002ee 1"));
        assert_eq!(text.matches(" bus - 47995016 ").count(), 2);
        assert!(!text.contains(" callback "));
        callback(0);
        assert_eq!(engine.in_flight.load(Ordering::Relaxed), 0);
    });
}

fn replay(rate: usize, fill: bool, first_us: i64, gap_us: i64, after_check_us: i64) -> (i64, u64) {
    // Reconstruct the December 24 reports at their original depth.
    const HISTORICAL_SLOTS: usize = 32;
    assert_eq!(TRANSFER_MS, 4);
    BUS.set(Bus {
        now_us: -142_000,
        evaluation_delay_us: after_check_us,
        ..Default::default()
    });
    with_engine(rate, fill, |engine| {
        for slot in 0..HISTORICAL_SLOTS {
            engine.submit(slot);
        }
        assert_eq!(engine.next_frame, TARGET - 4);
        // First transfer ends at -128 ms, second at -124 ms. These are
        // virtual times. The actual engine's Instant readings are not mocked.
        assert!(first_us >= -128_000 && first_us + gap_us >= -124_000);
        callback(first_us);
        assert_eq!(engine.next_frame, TARGET);
        assert!(engine.running);
        callback(first_us + gap_us);
        let (frame, lead) = BUS.with_borrow(|bus| {
            assert_eq!(bus.attempts.len(), 34);
            assert!(bus.attempts.windows(2).all(|a| a[1].0 == a[0].0 + 4));
            bus.attempts[33]
        });
        assert_eq!(frame, TARGET);
        assert_eq!(engine.running, lead > 0);
        assert_eq!(
            engine.next_frame,
            if lead > 0 { TARGET + 4 } else { TARGET }
        );
        let failure = engine.failure.lock().unwrap().clone();
        if lead <= 0 {
            assert!(
                failure
                    .unwrap()
                    .contains("output scheduling (IOReturn 0xe00002ee)")
            );
        } else {
            assert!(failure.is_none());
        }
        let failed = !engine.running;
        if failed {
            assert_eq!(engine.bus_frame(), Some(SAMPLE));
            engine.trace.anchor();
        }
        let mut history = String::new();
        engine.trace.append(&mut history);
        assert_eq!(history.matches(" write_begin ").count(), 34);
        assert_eq!(history.matches(" write_end ").count(), 34);
        assert_eq!(history.matches(" callback ").count(), 2);
        assert_eq!(history.matches(" fill ").count(), 34);
        assert_eq!(history.contains("0xe00002ee"), lead <= 0);
        assert_eq!(engine.trace.pending, if lead > 0 { 32 } else { 31 });
        let missing = engine.state.underrun_frames.load(Ordering::Relaxed);
        assert_eq!(missing == 0, fill);
        engine.running = false;
        while BUS.with_borrow(|bus| !bus.accepted.is_empty()) {
            callback(0);
        }
        assert_eq!(engine.in_flight.load(Ordering::Relaxed), 0);
        engine.retire_trace(failed);
        (lead, missing)
    })
}

#[test]
fn the_failed_schedule_reaches_one_private_playback_report() {
    use crate::diagnostics;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    if std::env::var_os("DSD_TRACE_TEST_CHILD").is_some() {
        diagnostics::start("offline");
        replay(705600, true, -128000, LAST_GAP_US, 0);
        diagnostics::report("playback", "control after healthy stream");
        replay(705600, true, -17804, LAST_GAP_US, 0);
        diagnostics::report("command", "unrelated command");
        diagnostics::report("playback", "expired output");
        diagnostics::report("playback", "later error");
        diagnostics::finish();
        return;
    }
    let folder = crate::test_dir::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "output::usb::stream::offline_deadline::the_failed_schedule_reaches_one_private_playback_report"])
        .env("DSD_TRACE_TEST_CHILD","1")
        .env("DSD_PLAYER_LOG_DIR",folder.path())
        .output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let files: Vec<_> = fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 4);
    let mut traced = 0;
    for file in files {
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let text = fs::read_to_string(file).unwrap();
        assert_eq!(
            text.contains("USB-Timing v1"),
            text.contains("Reason: expired output")
        );
        if text.contains("USB-Timing v1") {
            traced += 1;
            assert!(text.contains("write_end 1 45287694 0 0xe00002ee 31"));
            assert!(text.contains("bus - 45287745 123 0x00000000"));
            assert!(!text.contains("anchor_ticks=0 "));
            assert!(!text.contains("ns_per_tick=0/"));
        }
    }
    assert_eq!(traced, 1);
}

#[test]
fn isolated_gap_does_not_reproduce_the_deadline() {
    for rate in [88_200, 176_400, 352_800, 705_600] {
        assert_eq!(replay(rate, true, -128_000, LAST_GAP_US, 0), (61_196, 0));
        assert_eq!(replay(rate, true, -128_000, 89_713, 0), (38_287, 0));
    }
}

#[test]
fn different_histories_fit_the_same_observation() {
    // (previous service lateness, time after last callback timestamp
    // before the controller evaluates the write, time until sample)
    for (backlog, write_delay, sample_delay) in [
        (110_196, 0, REPORT_LAG_US),
        (0, 110_196, REPORT_LAG_US),
        (60_000, 50_196, REPORT_LAG_US),
    ] {
        let (lead, missing) = replay(705_600, true, -128_000 + backlog, LAST_GAP_US, write_delay);
        assert_eq!(lead, -49_000);
        assert_eq!(missing, 0);
        assert_eq!(sample_delay - lead, ((SAMPLE - TARGET) * 1000) as i64);
        eprintln!(
            "backlog={backlog} us, write delay={write_delay} us, sample delay={sample_delay} us, lead={lead} us"
        );
    }
}

#[test]
fn starvation_is_independent_of_expiry_in_this_model() {
    let (lead, shortage) = replay(705_600, false, -128_000, 4_000, 0);
    assert_eq!(lead, 124_000);
    assert!(shortage > 0);
    assert_eq!(replay(705_600, true, -15_804, LAST_GAP_US, 0), (-51_000, 0));
}

#[test]
fn repeated_small_delays_can_consume_the_lead_before_the_last_gap() {
    // A constructive counterexample with no single delay as large as the window.
    // Initial transfer starts at -244 ms, completes at -240 ms. The schedule
    // has 32 transfers already in flight before the first callback.
    let mut next = TARGET - 244;
    for _ in 0..32 {
        next = schedule_output(next, |_| 0).unwrap();
    }
    let mut now = -240_000i64;
    for i in 0..=28 {
        now = -240_000 + i * 4_000 + i * 110_196 / 28;
        next = schedule_output(next, |frame| {
            assert!((frame as i64 - TARGET as i64) * 1000 > now);
            0
        })
        .unwrap();
    }
    assert_eq!(next, TARGET);
    assert_eq!(now, -17_804);
    now += LAST_GAP_US;
    assert_eq!(now, 49_000);
    assert_eq!(TARGET + (now + REPORT_LAG_US) as u64 / 1000, SAMPLE);
    let result = schedule_output(next, |frame| {
        if (frame as i64 - TARGET as i64) * 1000 <= now {
            sys::kIOReturnIsoTooOld
        } else {
            0
        }
    });
    assert_eq!(result, Err(sys::kIOReturnIsoTooOld));
}

#[test]
fn the_final_code_alone_cannot_reveal_prior_write_attempts() {
    let late = sys::kIOReturnIsoTooOld;
    for statuses in [vec![late], vec![-1, late], vec![-1, -1, late]] {
        let mut attempts = statuses.into_iter();
        let result = schedule_output(TARGET, |frame| {
            assert_eq!(frame, TARGET);
            attempts.next().unwrap()
        });
        assert_eq!(result, Err(late));
        assert_eq!(attempts.next(), None);
    }
}

fn prime_with_feedback(bus: Bus, rate: usize, check: impl FnOnce(&Engine, &Bus)) {
    BUS.set(bus);
    with_engine(rate, true, |engine| {
        let mut data = [0u8; 4 * UFRAMES_PER_XFER];
        let mut frames = [sys::IOUSBLowLatencyIsocFrame::default(); UFRAMES_PER_XFER];
        engine.feedback_pipe = Some(2);
        engine.feedback = Some(Slot {
            data: data.as_mut_ptr().cast(),
            frames: frames.as_mut_ptr(),
            audio_frames: 0,
        });
        engine.prime();
        BUS.with_borrow(|b| check(engine, b));
        engine.running = false;
        while BUS.with_borrow(|b| !b.accepted.is_empty()) {
            callback(0);
        }
        assert_eq!(engine.in_flight.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn first_audio_window_follows_feedback_submission_even_when_the_call_outlasts_start_lead() {
    // Observed DSD512 first feedback submission took 12,048 microseconds.
    // The mock advances time, never forces a rejection for this case.
    for rate in [88_200, 176_400, 352_800, 705_600] {
        for (delay, first) in [(12_048, 53_505_682), (0, 53_505_670), (9_000, 53_505_679)] {
            prime_with_feedback(
                Bus {
                    feedback_delay_us: Some(delay),
                    ..Default::default()
                },
                rate,
                |engine, b| {
                    assert_eq!(b.feedback_starts, [53_505_670]);
                    assert_eq!(
                        b.attempts.first().map(|a| a.0),
                        Some(first),
                        "attempts={:?}",
                        b.attempts
                    );
                    assert_eq!(b.attempts.len(), NUM_SLOTS);
                    assert!(
                        b.attempts
                            .iter()
                            .enumerate()
                            .all(|(i, (frame, lead))| *frame == first + 4 * i as u64 && *lead > 0)
                    );
                    assert!(engine.running);
                    assert_eq!(engine.state.underrun_frames.load(Ordering::Relaxed), 0);
                    assert_eq!(engine.slots[0].audio_frames, rate as u64 / 250);
                    assert_eq!(engine.next_frame, first + WINDOW_MS);
                },
            );
        }
    }
}

#[test]
fn unavailable_start_clock_never_sends_unanchored_audio() {
    for read in [1, 3] {
        prime_with_feedback(
            Bus {
                feedback_delay_us: Some(0),
                fail_clock_read: Some(read),
                ..Default::default()
            },
            705600,
            |engine, b| {
                assert!(b.attempts.is_empty());
                assert!(!engine.running);
                assert!(
                    engine
                        .failure
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .contains("bus frame")
                );
            },
        );
    }
}

#[test]
fn feedback_failure_preserves_error_and_skips_all_audio() {
    prime_with_feedback(
        Bus {
            feedback_delay_us: Some(0),
            reject_feedback: true,
            ..Default::default()
        },
        705600,
        |engine, b| {
            assert_eq!(b.feedback_starts.len(), 3);
            assert!(b.attempts.is_empty());
            assert!(!engine.running);
            assert!(
                engine
                    .failure
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .contains("feedback endpoint")
            );
        },
    );
}

#[test]
fn startup_needs_a_successful_transfer_and_valid_explicit_feedback() {
    for valid in [false, true] {
        BUS.set(Bus {
            feedback_word: Some(if valid {
                (352800.0 / 8000.0 * 65536.0) as u32
            } else {
                0
            }),
            feedback_delay_us: Some(0),
            ..Default::default()
        });
        with_engine(352800, true, |engine| {
            let mut data = [0u8; 4 * UFRAMES_PER_XFER];
            let mut frames = [sys::IOUSBLowLatencyIsocFrame::default(); UFRAMES_PER_XFER];
            engine.feedback_pipe = Some(2);
            engine.feedback = Some(Slot {
                data: data.as_mut_ptr().cast(),
                frames: frames.as_mut_ptr(),
                audio_frames: 0,
            });
            engine.prime();
            callback(14_000);
            assert!(!engine.state.usb_start.ready(true));
            callback(14_000);
            assert_eq!(engine.state.usb_start.ready(true), valid);
            engine.running = false;
            while BUS.with_borrow(|b| !b.accepted.is_empty()) {
                callback(0);
            }
            assert_eq!(engine.in_flight.load(Ordering::Relaxed), 0);
        });
    }
}

#[test]
fn output_without_feedback_samples_the_clock_only_once() {
    BUS.set(Bus {
        feedback_delay_us: Some(0),
        ..Default::default()
    });
    with_engine(705600, true, |engine| {
        engine.prime();
        assert!(engine.state.usb_start.submitted.get().is_some());
        assert!(!engine.state.usb_start.ready(false));
        BUS.with_borrow(|b| {
            assert_eq!(b.clock_reads, 1);
            assert_eq!(b.attempts.len(), NUM_SLOTS);
            assert_eq!(b.attempts[0], (53_505_670, 10_000));
        });
        callback(14_000);
        assert!(engine.state.usb_start.ready(false));
        assert!(!engine.state.usb_start.ready(true));
        engine.running = false;
        while BUS.with_borrow(|b| !b.accepted.is_empty()) {
            callback(0);
        }
    });
}

// Dec 28, native DSD512. Replay the last 22 write returns relative to the
// rejected frame. Approximate the post-error bus sample as exactly +5 ms.
// This includes two long writes, catch-up, then a 129.664 ms callback gap.
// Only relative timing matters here. The mock evaluates each write at return.
fn december_gap(rate: usize, depth: usize, extra_delay_us: i64) -> i64 {
    const RETURNS_US: [i64; 22] = [
        -175502, -175285, -175224, -127908, -126122, -126051, -125960, -125744, -125665, -125599,
        -125561, -125508, -125397, -125352, -125237, -125129, -125057, -124887, -124823, -124778,
        -124686, 4993,
    ];
    BUS.set(Bus {
        now_us: -222_000,
        ..Default::default()
    });
    with_engine(rate, true, |engine| {
        // The first completed slot started 212 ms before the rejected frame.
        engine.next_frame = TARGET - 212;
        for slot in 0..depth {
            engine.submit(slot);
        }
        for (i, time) in RETURNS_US.into_iter().enumerate() {
            assert!(engine.running);
            callback(if i == RETURNS_US.len() - 1 {
                time + extra_delay_us
            } else {
                time
            });
        }
        let lead = BUS.with_borrow(|bus| bus.attempts.last().unwrap().1);
        assert_eq!(engine.running, lead > 0);
        if engine.running {
            // Return the remaining overdue completions in order, allowing
            // 100 us of service per callback while the bus keeps advancing.
            for i in 1..=32 {
                callback(RETURNS_US.last().unwrap() + extra_delay_us + i * 100);
                assert!(engine.running);
            }
            assert_eq!(engine.in_flight.load(Ordering::Relaxed), depth);
        } else {
            assert!(
                engine
                    .failure
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .contains("0xe00002ee")
            );
        }
        BUS.with_borrow(|bus| {
            assert!(
                bus.attempts
                    .windows(2)
                    .all(|pair| pair[1].0 == pair[0].0 + 4)
            );
        });
        assert_eq!(engine.state.underrun_frames.load(Ordering::Relaxed), 0);
        engine.running = false;
        while BUS.with_borrow(|b| !b.accepted.is_empty()) {
            callback(0);
        }
        assert_eq!(engine.in_flight.load(Ordering::Relaxed), 0);
        lead
    })
}

#[test]
fn december_deadline_and_catch_up() {
    for rate in [88_200, 176_400, 352_800, 705_600] {
        assert_eq!(december_gap(rate, 32, 0), -4993);
        assert_eq!(december_gap(rate, NUM_SLOTS, 0), 123_007);
        // A longer stall must still stop, never skip to a later frame.
        assert_eq!(december_gap(rate, NUM_SLOTS, 128_000), -4993);
    }
}

#[test]
fn pause_drains_only_submitted_audio_then_resume_and_seek_preserve_accounting() {
    for rate in [88_200, 176_400, 352_800, 705_600] {
        BUS.set(Bus {
            feedback_delay_us: Some(0),
            ..Default::default()
        });
        with_engine(rate, true, |engine| {
            engine.prime();
            let submitted: u64 = engine.slots.iter().map(|s| s.audio_frames).sum();
            assert_eq!(submitted, rate as u64 * WINDOW_MS / 1000);
            let remaining = engine.consumer.slots();
            engine.state.paused.store(true, Ordering::Relaxed);
            let mut now = START_LEAD as i64 * 1000;
            let mut step = || {
                now += TRANSFER_MS as i64 * 1000;
                callback(now);
            };
            for _ in 0..=NUM_SLOTS {
                step();
            }
            assert_eq!(engine.consumer.slots(), remaining);
            assert_eq!(
                engine.state.native_ring_frames.load(Ordering::Relaxed),
                (engine.consumer.slots() / engine.frame_bytes) as u64
            );
            assert_eq!(
                engine.state.frames_played.load(Ordering::Relaxed),
                submitted
            );
            assert!(engine.slots.iter().all(|s| s.audio_frames == 0));
            engine.state.paused.store(false, Ordering::Relaxed);
            step();
            assert!(engine.consumer.slots() < remaining);
            assert_eq!(
                engine.state.native_ring_frames.load(Ordering::Relaxed),
                (engine.consumer.slots() / engine.frame_bytes) as u64
            );
            assert_eq!(
                engine.state.frames_played.load(Ordering::Relaxed),
                submitted
            );
            engine.state.seeking.store(true, Ordering::Relaxed);
            engine.state.flush.store(true, Ordering::Release);
            step();
            assert!(!engine.state.flush.load(Ordering::Acquire));
            assert_eq!(engine.consumer.slots(), 0);
            assert_eq!(
                engine.state.native_ring_frames.load(Ordering::Relaxed),
                (engine.consumer.slots() / engine.frame_bytes) as u64
            );
            assert!(engine.slots.iter().all(|s| s.audio_frames == 0));
            assert_eq!(engine.state.underrun_frames.load(Ordering::Relaxed), 0);
            assert!(engine.running);
            engine.running = false;
            while BUS.with_borrow(|b| !b.accepted.is_empty()) {
                callback(0);
            }
            assert_eq!(engine.in_flight.load(Ordering::Relaxed), 0);
        });
    }
}

#[test]
fn native_resume_covers_the_measured_file_stall_and_preserves_payload() {
    use crate::output::usb::session::ReaderBuffer;
    // Round the 965.031 ms read up to a whole transfer. No wall clock,
    // device or actual media are needed. Start with a full paused ring.
    const STALL_US: u64 = 965_031;
    let stall_ms = STALL_US.div_ceil(TRANSFER_MS * 1000) * TRANSFER_MS;
    let rate = 705_600;
    let requested = rate * stall_ms / 1000;
    for override_ms in [Some(500), None] {
        with_engine(rate as usize, false, |engine| {
            let capacity = ReaderBuffer::new(rate as u32, engine.frame_bytes, override_ms).frames;
            let bytes = capacity as usize * engine.frame_bytes;
            let (mut producer, consumer) = rtrb::RingBuffer::new(bytes);
            engine.consumer = consumer;
            // Distinct left/right bytes across the wrap point.
            let payload: Vec<u8> = (0..bytes + 8).map(|i| (i % 251) as u8).collect();
            producer
                .write_chunk_uninit(bytes)
                .unwrap()
                .fill_from_iter(payload[..bytes].iter().copied());
            engine.state.paused.store(true, Ordering::Relaxed);
            assert_eq!(engine.fill(&mut [0; 8]), 0);
            assert_eq!(engine.consumer.slots(), bytes);
            engine.state.paused.store(false, Ordering::Relaxed);

            let mut out = vec![0; requested as usize * engine.frame_bytes];
            let audio = engine.fill(&mut out);
            let missing = engine.state.underrun_frames.load(Ordering::Relaxed);
            if override_ms.is_some() {
                assert_eq!(missing, requested - rate / 2);
                assert!(out[bytes..].iter().all(|&b| b == DSD_SILENCE_BYTE));
            } else {
                assert_eq!(missing, 0);
                assert_eq!(audio, requested);
                assert_eq!(engine.consumer.slots(), bytes - out.len());
            }
            let played = audio as usize * engine.frame_bytes;
            assert_eq!(out[..played], payload[..played]);
            // The first new frame goes at the head of the wrapped ring.
            producer
                .write_chunk_uninit(8)
                .unwrap()
                .fill_from_iter(payload[bytes..].iter().copied());
            let mut tail = vec![0; bytes - played + 8];
            assert_eq!(engine.fill(&mut tail), capacity - audio + 1);
            assert_eq!(tail, payload[played..]);
            assert_eq!(
                engine.state.underrun_frames.load(Ordering::Relaxed),
                missing
            );
        });
    }
}
