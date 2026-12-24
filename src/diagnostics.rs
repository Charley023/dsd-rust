//! Local failure reports. Called from the command and playback workers, never from
//! a render callback or USB completion. A live session leaves a recovery snapshot.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::output::usb::trace::Trace;
use crate::player::{DeviceInfo, Progress, TrackInfo};
use crate::reader::TrackRef;

const KEEP: usize = 30;
static SESSION: OnceLock<Session> = OnceLock::new();
static WARNINGS: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Session {
    directory: PathBuf,
    pending: PathBuf,
    header: String,
    state: Mutex<State>,
    timing: Mutex<Option<Trace>>,
}

#[derive(Default)]
struct State {
    context: String,
    checkpoint: Option<Instant>,
    index: Option<usize>,
    paused: bool,
    active: bool,
    progress: Option<Progress>,
    last_underrun: Option<Instant>,
}

fn timestamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn utc(ms: u128) -> String {
    let seconds = (ms / 1000) as libc::time_t;
    let mut time = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: gmtime_r writes the caller-owned tm on success.
    if unsafe { libc::gmtime_r(&seconds, time.as_mut_ptr()) }.is_null() {
        return format!("{ms} Unix ms");
    }
    let t = unsafe { time.assume_init() };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec,
        ms % 1000
    )
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

// Acquisition traces and failure reports have separate budgets. Numeric
// ordering also handles multiple saves within the same millisecond.
fn prune(directory: &Path) -> io::Result<()> {
    let mut reports = Vec::new();
    let mut claims = Vec::new();
    for entry in fs::read_dir(directory)?.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".log")) else {
            continue;
        };
        let (group, tail, claim) = if let Some(tail) = stem.strip_prefix("USB-Events-") {
            (&mut claims, tail, true)
        } else if let Some(tail) = stem.strip_prefix("DSD-") {
            (&mut reports, tail, false)
        } else {
            continue;
        };
        let mut parts = tail.splitn(3, '-');
        let (Some(stamp), Some(pid), Some(suffix)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(stamp), Ok(pid)) = (stamp.parse::<u128>(), pid.parse::<u32>()) else {
            continue;
        };
        let sequence = if claim {
            let Ok(number) = suffix.parse::<u64>() else {
                continue;
            };
            if stem != format!("USB-Events-{stamp}-{pid}-{number}") {
                continue;
            }
            number
        } else {
            0
        };
        group.push((stamp, pid, sequence, entry.path()));
    }
    for mut files in [reports, claims] {
        files.sort_unstable();
        for (_, _, _, old) in files.iter().rev().skip(KEEP) {
            let _ = fs::remove_file(old);
        }
    }
    Ok(())
}

fn recover(directory: &Path) -> io::Result<()> {
    for entry in fs::read_dir(directory)?.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|s| s.strip_prefix("session-"))
            .and_then(|s| s.strip_suffix(".pending"))
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|pid| *pid > 0)
        else {
            continue;
        };
        // Signal zero only checks whether a different player is still running.
        if pid != std::process::id() as i32
            && (unsafe { libc::kill(pid, 0) } == 0
                || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH))
        {
            continue;
        }
        let recovered = directory.join(format!("DSD-{}-{pid}-unexpected-exit.log", timestamp()));
        let _ = fs::rename(entry.path(), recovered);
    }
    prune(directory)
}

pub fn start(mode: &str) {
    let directory = std::env::var_os("DSD_PLAYER_LOG_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Logs/DSD Player"))
        });
    let Some(directory) = directory else { return };
    let pid = std::process::id();
    let gui = std::env::var("DSD_PLAYER_GUI_PID")
        .map(|pid| {
            format!(
                " | app PID {pid} | {}",
                std::env::var("DSD_PLAYER_OS").unwrap_or_default()
            )
        })
        .unwrap_or_default();
    let session = Session {
        pending: directory.join(format!("session-{pid}.pending")),
        directory,
        header: format!(
            "DSD Player {} | {mode} | {} {} | PID {pid}{gui}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        state: Mutex::new(State::default()),
        timing: Mutex::new(None),
    };
    if let Err(error) = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&session.directory)
        .and_then(|()| recover(&session.directory))
    {
        eprintln!("Could not prepare playback diagnostics: {error}");
    }
    let _ = SESSION.set(session);
    checkpoint("state = idle".into(), None);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(
            "panic",
            &format!("{info}\n{}", std::backtrace::Backtrace::force_capture()),
        );
        previous(info);
    }));
}

// Successful claims stay in memory until Stop or Quit. Never delay native
// stream startup with a file write. Failures are saved as soon as cleanup ends.
static NATIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn native_trace(text: String, acquired: bool) {
    if acquired {
        let mut pending = NATIVE.lock().unwrap_or_else(|e| e.into_inner());
        if pending.len() == 8 {
            pending.remove(0);
        }
        pending.push(text);
    } else {
        save_native(&text);
    }
}

fn save_native(text: &str) {
    let Some(session) = SESSION.get() else { return };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "USB-Events-{}-{}-{}.log",
        timestamp(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    if let Err(error) = write_private(&session.directory.join(name), text.as_bytes())
        .and_then(|()| prune(&session.directory))
    {
        eprintln!("Could not save or rotate native trace: {error}");
    }
}

fn flush_native() {
    let pending = std::mem::take(&mut *NATIVE.lock().unwrap_or_else(|e| e.into_inner()));
    for text in pending {
        save_native(&text);
    }
}

// Only called after removing the USB run-loop source. Formatting and I/O
// stay on the existing error-report path, after the worker returns the DAC.
pub fn queue_usb_timing(trace: Trace) {
    if let Some(session) = SESSION.get() {
        *session.timing.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace);
    }
}

pub fn finish() {
    flush_native();
    if let Some(session) = SESSION.get() {
        if session
            .timing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
        {
            report("shutdown", "Native USB stream failed during shutdown");
        }
        let _ = fs::remove_file(&session.pending);
    }
}

// Keep recent helper diagnostics in memory, including messages normally lost
// when Finder launches the app with stderr redirected to /dev/null.
pub struct Recent;
impl Write for Recent {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Ok(mut tail) = WARNINGS.lock() {
            tail.extend_from_slice(bytes);
            let excess = tail.len().saturating_sub(8192);
            tail.drain(..excess);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn snapshot(context: &str, progress: Option<Progress>) -> String {
    let mut text = format!("{context}\n");
    if let Some(p) = progress {
        text.push_str(&format!(
            "elapsed_seconds = {:.3}\ntrack_frames = {}\nqueued_frames = {}\nqueue_capacity = {}\nunderrun_frames = {}\n",
            p.elapsed, p.frames_played, p.queued_frames, p.queue_frames, p.underrun_frames
        ));
    }
    text
}

fn checkpoint(context: String, progress: Option<Progress>) {
    let Some(session) = SESSION.get() else { return };
    let context = format!("{}\n{context}", session.header);
    let text = format!(
        "Last snapshot = {}\n{}",
        utc(timestamp()),
        snapshot(&context, progress)
    );
    if let Ok(mut state) = session.state.lock() {
        state.context = context;
        state.checkpoint = Some(Instant::now());
        state.progress = progress;
    }
    let tmp = session.pending.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    if let Err(error) =
        write_private(&tmp, text.as_bytes()).and_then(|()| fs::rename(&tmp, &session.pending))
    {
        eprintln!("Could not save playback snapshot: {error}");
    }
}

pub fn opening(track: &TrackRef, index: usize, device: &str) {
    let Some(session) = SESSION.get() else { return };
    if let Ok(mut state) = session.state.lock() {
        state.active = true;
        state.index = None;
        state.last_underrun = None;
    }
    checkpoint(
        format!(
            "state = opening\ntrack = {}\nqueue_index = {index}\noutput = {device}",
            track.label()
        ),
        None,
    );
}

pub fn stopped() {
    flush_native();
    if let Some(session) = SESSION.get()
        && let Ok(mut state) = session.state.lock()
        && state.active
    {
        state.active = false;
        drop(state);
        checkpoint("state = stopped".into(), None);
    }
}

pub fn observe(
    track: &TrackRef,
    index: usize,
    info: &TrackInfo,
    device: &DeviceInfo,
    progress: Progress,
    paused: bool,
) {
    let Some(session) = SESSION.get() else { return };
    let Ok(mut state) = session.state.lock() else {
        return;
    };
    // Group a continuous starvation episode into one report, then re-arm.
    let underrun = progress.underrun_frames > state.progress.unwrap_or_default().underrun_frames
        && state
            .last_underrun
            .replace(Instant::now())
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
    state.progress = Some(progress);
    if !underrun
        && state.index == Some(index)
        && state.paused == paused
        && state
            .checkpoint
            .is_some_and(|at| at.elapsed() < Duration::from_secs(5))
    {
        return;
    }
    state.index = Some(index);
    state.paused = paused;
    drop(state);
    checkpoint(
        format!(
            "state = {}\ntrack = {}\nqueue_index = {index}\nsource = {} {}\noutput = {}\ncarrier = {} {} Hz {}\nexclusive = {}\nmixing_disabled = {}\nbuffer_frames = {}",
            if paused { "paused" } else { "playing" },
            track.label(),
            info.container,
            info.format,
            device.name,
            device.carrier,
            device.pcm_rate,
            device.transport,
            device.exclusive,
            device.mixing_disabled,
            device.buffer_frames,
        ),
        Some(progress),
    );
    if underrun {
        report("underrun", "Playback buffer ran dry");
    }
}

pub fn output_error(message: String) {
    tracing::warn!("{message}");
    report("output", &message);
}

pub fn report(kind: &str, reason: &str) {
    flush_native();
    let Some(session) = SESSION.get() else { return };
    let context = session
        .state
        .try_lock()
        .map(|state| snapshot(&state.context, state.progress))
        .unwrap_or_else(|_| session.header.clone());
    let warnings = WARNINGS
        .try_lock()
        .map(|tail| String::from_utf8_lossy(&tail).into_owned())
        .unwrap_or_default();
    let now = timestamp();
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "DSD-{now}-{}-{kind}-{:08}.log",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let mut text = format!(
        "Event = {kind}\nUTC = {}\nLast observed playback\n{context}\nReason: {reason}\n\nRecent helper messages:\n{warnings}",
        utc(now)
    );
    if matches!(kind, "playback" | "shutdown") {
        let pending = session
            .timing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(timing) = pending {
            timing.append(&mut text);
        }
    }
    if let Err(error) = write_private(&session.directory.join(name), text.as_bytes())
        .and_then(|()| prune(&session.directory))
    {
        eprintln!("Could not save playback report: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioFormat;
    use crate::dsd::{DsdFormat, DsdRate};

    #[test]
    fn acquisition_logs_rotate_independently_and_leave_unrelated_files_alone() {
        let tmp = crate::test_dir::tempdir().unwrap();
        let dir = tmp.path();
        for n in 0..35 {
            fs::write(dir.join(format!("USB-Events-1000-55-{n}.log")), b"usb").unwrap();
            fs::write(
                dir.join(format!("DSD-{n}-55-playback-00000000.log")),
                b"report",
            )
            .unwrap();
        }
        let unrelated = [
            "USB-Events-1-55-x.log",
            "USB-Events-1-55-1.backup",
            "USB-Events-1-55-1-extra.log",
            "session-55.pending",
            "USB-Events--55-1.log",
        ];
        for name in unrelated {
            fs::write(dir.join(name), b"keep").unwrap();
        }
        std::os::unix::fs::symlink(
            dir.join("session-55.pending"),
            dir.join("USB-Events-1-55-1.log"),
        )
        .unwrap();
        prune(dir).unwrap();
        for n in 0..35 {
            assert_eq!(
                dir.join(format!("USB-Events-1000-55-{n}.log")).exists(),
                n >= 5
            );
            assert_eq!(
                dir.join(format!("DSD-{n}-55-playback-00000000.log"))
                    .exists(),
                n >= 5
            );
        }
        for name in unrelated {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"keep");
        }
        assert!(dir.join("USB-Events-1-55-1.log").is_symlink());
    }

    #[test]
    fn playback_reports() {
        // Install the real process-wide hook in an isolated copy of this test.
        if std::env::var_os("DSD_TEST_PANIC").is_none() {
            let folder = crate::test_dir::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::tests::playback_reports"])
                .env("DSD_TEST_PANIC", "1")
                .env("DSD_PLAYER_LOG_DIR", folder.path())
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let reports: Vec<_> = fs::read_dir(folder.path())
                .unwrap()
                .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
                .collect();
            assert_eq!(reports.len(), 2);
            assert!(reports.iter().all(|text| text.contains("test.iso track 2")
                && text.contains("DSD64")
                && text.contains("DoP 176400 Hz")
                && text.contains("simulated warning")
                && !text.contains("/private/test.iso")));
            assert!(
                reports.iter().any(|text| text.contains("Event = underrun")
                    && text.contains("underrun_frames = 8"))
            );
            assert!(reports.iter().any(|text| text.contains("Event = panic")
                && text.contains("synthetic failure")
                && text.contains("underrun_frames = 12")));
            return;
        }
        start("test");
        let track = TrackRef::of_disc("/private/test.iso".into(), 2);
        let info = TrackInfo {
            container: "SACD",
            tags: Default::default(),
            format: AudioFormat::Dsd(DsdFormat {
                rate: DsdRate::new(2_822_400),
                channels: 2,
            }),
            duration: 10.0,
            total_frames: 1_764_000,
        };
        let device = DeviceInfo {
            stream_id: 1,
            output_channels: 2,
            storage_bits: 32,
            usb: None,
            name: "Test DAC".into(),
            carrier: "DoP",
            bits: 24,
            pcm_rate: 176_400,
            buffer_frames: 512,
            transport: "integer",
            exclusive: true,
            mixing_disabled: true,
            volume: None,
        };
        opening(&track, 1, &device.name);
        writeln!(Recent, "simulated warning").unwrap();
        for underrun_frames in [0, 8, 12] {
            observe(
                &track,
                1,
                &info,
                &device,
                Progress {
                    underrun_frames,
                    ..Progress::default()
                },
                false,
            );
        }
        let _ = std::panic::catch_unwind(|| panic!("synthetic failure"));
        finish();
    }
}
