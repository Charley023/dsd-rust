//! Exercise the shipped helper over its actual stdin/stdout entry point without claiming a DAC.
#[path = "../src/test_dir.rs"]
mod test_dir;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

fn bridge(dir: &Path, managed: bool) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dsd-rust"));
    command
        .env("DSD_PLAYER_LOG_DIR", dir)
        .env_remove("DSD_PLAYER_GUI_PID");
    if managed {
        command.env("DSD_PLAYER_GUI_PID", std::process::id().to_string());
    }
    command
        .arg("gui-bridge")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect()
}

#[test]
fn bridge_negotiates_recovers_from_errors_and_exits_on_eof_or_quit() {
    for quit in [false, true] {
        let logs = test_dir::tempdir().unwrap();
        let mut child = bridge(logs.path(), false);
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        for (command, expected) in [
            ("HELLO\t2", "ERROR\t"),
            ("HELLO\t1", "READY\t1\n"),
            ("OUTPUTS", "OUTPUTS\t"),
            ("PLAY\tMissing DAC\t0", "ERROR\t"),
            ("REPEAT\tqueue", "STATUS\tstopped\t"),
            ("QUEUE\t/missing.dsf\t\t", "STATUS\tstopped\t"),
            ("PLAY\tMissing DAC\t0\tNaN", "ERROR\tinvalid start position"),
            ("ARTWORK\t/missing.dsf\t", "ARTWORK\t/missing.dsf\t"),
            ("SEEK_AT\t0\t12.25", "STATUS\tstopped\t"),
            ("SEEK_AT\t0\tNaN", "ERROR\tinvalid seek position"),
            ("DIAGNOSTICS", "DIAGNOSTICS\t1\tstate\tstopped\terror\t\n"),
            (
                "STATUS_DETAIL",
                "STATUS\tstopped\t0\t0\t0\t\t\t\t0\t\t\t\tDIAGNOSTICS\t1\tstate\tstopped\terror\t\n",
            ),
            ("STATUS", "STATUS\tstopped\t"),
            ("OPEN\t/missing/path/for/gui/test", "ERROR\t"),
            ("STOP", "STATUS\tstopped\t"),
        ] {
            writeln!(input, "{command}").unwrap();
            let mut response = String::new();
            output.read_line(&mut response).unwrap();
            assert!(response.starts_with(expected), "{command}: {response}");
        }
        for action in ["PLAY", "START"] {
            writeln!(input, "{action}\tmissing-device-uid-for-regression\t0").unwrap();
            let mut error = String::new();
            output.read_line(&mut error).unwrap();
            let message = error
                .strip_prefix("ERROR\t")
                .unwrap()
                .trim_end_matches('\n');
            assert!(!message.is_empty());
            writeln!(input, "DIAGNOSTICS").unwrap();
            let mut diagnostic = String::new();
            output.read_line(&mut diagnostic).unwrap();
            assert_eq!(
                diagnostic,
                format!("DIAGNOSTICS\t1\tstate\tstopped\terror\t{message}\n")
            );
        }
        if quit {
            writeln!(input, "QUIT").unwrap();
            let mut bye = String::new();
            output.read_line(&mut bye).unwrap();
            assert_eq!(bye, "BYE\n");
        }
        drop(input);
        assert!(child.wait().unwrap().success());
        let reports = files(logs.path());
        assert_eq!(reports.len(), 6); // playback requests only, no reports for HELLO or clean exit
        let mut missing = 0;
        for path in reports {
            assert!(path.extension().unwrap() == "log");
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let text = fs::read_to_string(path).unwrap();
            if text.contains("missing-device-uid-for-regression") {
                assert!(text.contains("track = missing.dsf"));
                assert!(text.contains("Reason: START:") || text.contains("Reason: PLAY:"));
                missing += 1;
            }
        }
        assert_eq!(missing, 2);
    }
}

#[test]
fn managed_eof_records_app_loss_and_quit_is_clean() {
    for quit in [true, false] {
        let logs = test_dir::tempdir().unwrap();
        let mut child = bridge(logs.path(), true);
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "HELLO\t1").unwrap();
        if quit {
            writeln!(input, "QUIT").unwrap();
        }
        drop(input);
        assert!(child.wait().unwrap().success());
        let reports = files(logs.path());
        if quit {
            assert!(reports.is_empty());
        } else {
            assert_eq!(reports.len(), 1);
            let text = fs::read_to_string(&reports[0]).unwrap();
            assert!(text.contains("unexpected-exit") && text.contains("without sending QUIT"));
        }
    }
}

#[test]
fn only_an_abandoned_snapshot_is_recovered_on_next_launch() {
    let logs = test_dir::tempdir().unwrap();
    let mut first = bridge(logs.path(), false);
    writeln!(first.stdin.as_mut().unwrap(), "HELLO\t1").unwrap();
    let mut ready = String::new();
    BufReader::new(first.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready, "READY\t1\n");
    let marker = logs.path().join(format!("session-{}.pending", first.id()));
    assert!(bridge(logs.path(), false).wait().unwrap().success());
    assert_eq!(files(logs.path()), std::slice::from_ref(&marker));
    first.kill().unwrap();
    first.wait().unwrap();
    let snapshot = fs::read_to_string(&marker).unwrap();
    assert!(snapshot.contains("state = idle"));
    assert!(bridge(logs.path(), false).wait().unwrap().success());
    let reports = files(logs.path());
    assert_eq!(reports.len(), 1);
    assert!(
        reports[0]
            .to_string_lossy()
            .ends_with("unexpected-exit.log")
    );
    assert_eq!(fs::read_to_string(&reports[0]).unwrap(), snapshot);
}

#[test]
fn cli_failure_preserves_the_error_and_limits_local_history() {
    let logs = test_dir::tempdir().unwrap();
    for stamp in 0..30 {
        fs::write(
            logs.path().join(format!("DSD-{stamp:013}-1-playback.log")),
            "",
        )
        .unwrap();
    }
    let unrelated = logs.path().join("DSD-notes.log");
    fs::write(&unrelated, "unrelated").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_dsd-rust"))
        .env("DSD_PLAYER_LOG_DIR", logs.path())
        .args([
            "play",
            "--device",
            "missing-device-uid-for-regression",
            "/missing.dsf",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(files(logs.path()).len(), 31);
    assert!(
        !logs
            .path()
            .join("DSD-0000000000000-1-playback.log")
            .exists()
    );
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "unrelated");
    let report = files(logs.path())
        .into_iter()
        .find(|p| p.to_string_lossy().contains("-playback-"))
        .unwrap();
    let text = fs::read_to_string(report).unwrap();
    assert!(text.contains("Reason:") && text.contains("missing-device-uid-for-regression"));
    assert!(text.contains("CLI") && text.contains("missing.dsf"));
}

#[test]
fn stop_and_quit_pass_stalled_artwork_and_metadata_in_fifo_order() {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let mut failures = Vec::new();
    for (request, command) in [
        ("ARTWORK", "STOP"),
        ("MEDIA_INFO", "QUIT"),
        ("ARTWORK", "SEEK_AT\t0\t15"),
        ("DETAILS_MEDIA", "STOP"),
    ] {
        let dir = test_dir::tempdir().unwrap();
        let path = dir.path().join("slow.dsf");
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let mut child = bridge(dir.path(), false);
        let mut input = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        writeln!(input, "HELLO\t1").unwrap();
        assert_eq!(lines.next().unwrap().unwrap(), "READY\t1");
        writeln!(input, "{request}\t{}\t", path.display()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let writer = loop {
            if let Ok(w) = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
            {
                break w;
            }
            assert!(Instant::now() < deadline, "reader did not open FIFO");
            std::thread::sleep(Duration::from_millis(5));
        };
        let (send, recv) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in lines {
                send.send(line.unwrap()).unwrap()
            }
        });
        let start = Instant::now();
        writeln!(input, "{command}").unwrap();
        let first = recv.recv_timeout(Duration::from_millis(750));
        if first.is_err() {
            failures.push(request);
        }
        drop(writer);
        let read = || recv.recv_timeout(Duration::from_secs(3)).unwrap();
        let reply = first.unwrap_or_else(|_| read());
        let response = read();
        eprintln!("{request} -> {command}: {:?}", start.elapsed());
        if !failures.contains(&request) {
            assert!(reply.starts_with("ERROR\t"), "{reply}");
        }
        if command != "QUIT" {
            assert!(response.starts_with("STATUS\tstopped\t"));
            writeln!(input, "STATUS\nQUIT").unwrap();
            assert!(read().starts_with("STATUS\tstopped\t"));
            assert_eq!(read(), "BYE");
        } else {
            assert_eq!(response, "BYE");
        }
        assert!(child.wait().unwrap().success());
        reader.join().unwrap();
        assert!(recv.try_recv().is_err());
    }
    assert!(failures.is_empty(), "waited for storage: {failures:?}");
}
