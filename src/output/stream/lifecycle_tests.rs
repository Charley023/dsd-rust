//! No HAL calls. Each test owns a simulated registration on its own thread.
use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Faults {
    fail: Vec<&'static str>,
    calls: Vec<&'static str>,
}
thread_local! {static HAL: RefCell<Faults> = RefCell::default();}
pub(crate) fn inject(fail: &[&'static str]) {
    HAL.with(|h| {
        *h.borrow_mut() = Faults {
            fail: fail.to_vec(),
            calls: vec![],
        }
    });
}
fn call(name: &'static str) -> OSStatus {
    HAL.with(|h| {
        let mut h = h.borrow_mut();
        h.calls.push(name);
        if h.fail.contains(&name) { -1 } else { 0 }
    })
}
pub(crate) fn calls() -> Vec<&'static str> {
    HAL.with(|h| h.borrow().calls.clone())
}
pub(super) unsafe fn stop(id: u32, proc: AudioDeviceIOProcID) -> OSStatus {
    assert!(id == 0 && proc.is_some());
    call("stop")
}
pub(super) unsafe fn destroy(id: u32, proc: AudioDeviceIOProcID) -> OSStatus {
    assert!(id == 0 && proc.is_some());
    call("destroy")
}
pub(super) unsafe fn create(
    id: u32,
    proc: AudioDeviceIOProcID,
    _: *mut c_void,
    out: &mut AudioDeviceIOProcID,
) -> OSStatus {
    assert!(id == 0 && proc.is_some());
    let status = call("create");
    if status == 0 {
        *out = proc;
    }
    status
}
pub(crate) fn output(running: bool) -> Output {
    let (context, state) = super::tests::context(&[1, 2], 2);
    let layout = unsafe { std::mem::zeroed() };
    Output {
        device: Device(0),
        stream: Stream(0),
        proc_id: Some(io_proc),
        context: Box::into_raw(Box::new(context)),
        original_format: layout,
        original_rate: 44100.,
        original_virtual: layout,
        original_buffer: None,
        mixing_disabled: false,
        hogged: false,
        running,
        closed: false,
        restore_mixing: false,
        displaced_output: None,
        physical_layout: layout,
        virtual_layout: layout,
        encoding: Encoding::Float32,
        buffer_frames: 0,
        state,
    }
}

#[test]
fn failed_retirement_keeps_callback_storage_live() {
    for fail in [&["stop"][..], &["destroy"], &["stop", "destroy"]] {
        inject(fail);
        let stream = output(true);
        let context = stream.context;
        let state = stream.state.clone();
        drop(stream);
        assert_eq!(calls(), ["stop", "destroy"]);
        assert_eq!(
            Arc::strong_count(&state),
            2,
            "HAL may still call the client"
        );
        assert!(state.silence.load(Ordering::Acquire));
        // Only this simulator can prove that no later callback will run.
        let mut client = unsafe { Box::from_raw(context) };
        client.fill(&mut [0; 16], 2);
        drop(client);
        assert_eq!(Arc::strong_count(&state), 1);
    }
}
#[test]
fn failed_unbind_never_installs_another_callback() {
    inject(&["destroy"]);
    let mut stream = output(false);
    let context = stream.context;
    let state = stream.state.clone();
    let result = stream.create_proc();
    drop(stream);
    assert!(result.is_err());
    assert_eq!(calls(), ["destroy"]);
    assert_eq!(Arc::strong_count(&state), 2);
    drop(unsafe { Box::from_raw(context) });
}
#[test]
fn successful_sessions_retire_exactly_once() {
    for _ in 0..256 {
        inject(&[]);
        let stream = output(true);
        let state = stream.state.clone();
        drop(stream);
        assert_eq!(calls(), ["stop", "destroy"]);
        assert_eq!(Arc::strong_count(&state), 1);
    }
}

#[test]
fn startup_rebind_and_rollback_preserve_both_errors() {
    for fault in ["create", "destroy"] {
        inject(&["start", fault, "restore"]);
        let mut stream = output(false);
        let context = stream.context;
        let state = stream.state.clone();
        let start = stream.start_with(&AtomicBool::new(false), |_| Ok(()), |_, _| call("start"));
        let result =
            crate::player::with_handback(start, stream.close_with(restore_failure)).unwrap_err();
        assert!(result.is::<CleanupFailure>());
        let message = format!("{result:#}");
        assert!(
            message.contains("AudioDeviceStart")
                && message.contains("restore")
                && message.contains(if fault == "create" {
                    "AudioDeviceCreate"
                } else {
                    "AudioDeviceDestroy"
                }),
            "{message}"
        );
        drop(stream);
        if fault == "destroy" {
            assert_eq!(calls(), ["start", "destroy", "restore"]);
            assert_eq!(Arc::strong_count(&state), 2);
            drop(unsafe { Box::from_raw(context) });
        } else {
            assert_eq!(calls(), ["start", "destroy", "create", "restore"]);
            assert_eq!(Arc::strong_count(&state), 1);
        }
    }
}

fn restore_failure() -> Result<()> {
    assert_ne!(call("restore"), 0);
    bail!("device disconnected during restore")
}

#[test]
fn disconnect_during_close_preserves_every_failure_and_never_retries() {
    inject(&["stop", "destroy", "restore"]);
    let mut stream = output(true);
    let context = stream.context;
    let state = stream.state.clone();
    let result = crate::player::with_handback::<()>(
        Err(anyhow!("reader failed")),
        stream.close_with(restore_failure),
    )
    .unwrap_err();
    let message = format!("{result:#}");
    for reason in [
        "reader failed",
        "AudioDeviceStop",
        "AudioDeviceDestroy",
        "disconnected",
    ] {
        assert!(message.contains(reason), "{message}");
    }
    assert!(result.is::<CleanupFailure>());
    stream.close_with(|| panic!("double restore")).unwrap();
    drop(stream);
    assert_eq!(calls(), ["stop", "destroy", "restore"]);
    assert_eq!(Arc::strong_count(&state), 2);
    drop(unsafe { Box::from_raw(context) });
}

#[test]
fn partial_start_rolls_back_without_stopping_an_unstarted_proc() {
    for _ in 0..64 {
        inject(&["restore"]);
        let mut stream = output(false);
        let state = stream.state.clone();
        let failed = stream.start_with(
            &AtomicBool::new(false),
            |_| bail!("layout changed"),
            |_, _| panic!("unexpected start"),
        );
        let message = format!(
            "{:#}",
            crate::player::with_handback(failed, stream.close_with(restore_failure)).unwrap_err()
        );
        assert!(message.contains("layout changed") && message.contains("disconnected"));
        drop(stream);
        assert_eq!(calls(), ["destroy", "restore"]);
        assert_eq!(Arc::strong_count(&state), 1);
    }
}

#[test]
fn cancelled_layout_check_cannot_start_a_callback() {
    inject(&[]);
    let mut stream = output(false);
    let cancel = AtomicBool::new(false);
    let result = stream.start_with(
        &cancel,
        |_| {
            cancel.store(true, Ordering::Release);
            Ok(())
        },
        |_, _| call("start"),
    );
    drop(stream);
    assert!(result.unwrap_err().is::<crate::player::PlaybackCancelled>());
    assert_eq!(calls(), ["destroy"]);
}

#[test]
fn failed_probe_rollback_is_distinct_from_an_unsupported_rate() {
    let result = finish_probe(
        Err(anyhow!("format refused")),
        Err(anyhow!("device disconnected")),
    );
    let error = result.unwrap_err();
    assert!(error.is::<CleanupFailure>());
    let message = format!("{error:#}");
    assert!(message.contains("format refused") && message.contains("device disconnected"));
    assert!(!finish_probe(Err(anyhow!("format refused")), Ok(())).unwrap());
    assert!(finish_probe(Ok(()), Ok(())).unwrap());
    assert!(finish_probe(Ok(()), Err(anyhow!("lost rate"))).is_err());
}

pub(crate) fn simulated_restore_failure() -> Result<()> {
    inject(&["restore"]);
    output(false).close_with(restore_failure)
}

#[test]
fn handover_trace_distinguishes_blocked_start_from_retry_and_stop() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    // Isolate the process-wide diagnostics session and its panic hook.
    if std::env::var_os("DSD_TEST_HANDOVER").is_none() {
        let dir = crate::test_dir::tempdir().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "output::stream::lifecycle_tests::handover_trace_distinguishes_blocked_start_from_retry_and_stop"])
            .env("DSD_TEST_HANDOVER", "1")
            .env("DSD_PLAYER_LOG_DIR", dir.path())
            .output().unwrap();
        assert!(child.status.success(), "{child:?}");
        let mut traces = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("DSD-Handover-")
            })
            .map(|path| {
                assert_eq!(
                    fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
                fs::read_to_string(path).unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(traces.len(), 2);
        traces.sort_by_key(|trace| !trace.contains("sequence=0 "));
        let failed = &traces[0];
        let retry = &traces[1];
        assert!(failed.contains("reason=playback dropped=0"));
        assert!(failed.contains("AudioDeviceStart_end status=35"));
        assert!(failed.contains("hal_close_end ok=true"));
        assert!(!failed.contains("AudioDeviceStop_end"));
        assert!(!failed.contains("test.dsf"));
        assert!(retry.contains("reason=stopped dropped=0"));
        assert!(retry.contains("AudioDeviceStart_end status=0"));
        assert!(retry.contains("AudioDeviceStop_end status=0"));
        assert!(!retry.contains("status=35"));
        let mut last = 0;
        for trace in &traces {
            for line in trace.lines().skip(2) {
                let now = line.split_once(' ').unwrap().0.parse::<u128>().unwrap();
                assert!(now >= last);
                last = now;
            }
        }
        return;
    }

    crate::diagnostics::start("test");
    inject(&[]);
    let stop = AtomicBool::new(false);
    let mut first = output(false);
    let error = first
        .start_with(
            &stop,
            |_| Ok(()),
            |_, _| {
                std::thread::sleep(START_TIMEOUT);
                EAGAIN
            },
        )
        .unwrap_err();
    assert!(
        error
            .downcast_ref::<DeviceBusy>()
            .unwrap()
            .blocked_for_start_timeout()
    );
    first.close().unwrap();
    crate::diagnostics::report("playback", "test.dsf simulated failure");
    crate::diagnostics::stopped();

    let mut second = output(false);
    second.start_with(&stop, |_| Ok(()), |_, _| 0).unwrap();
    second.close().unwrap();
    crate::diagnostics::stopped();
    crate::diagnostics::finish();
    assert_eq!(calls(), ["destroy", "stop", "destroy"]);
}
