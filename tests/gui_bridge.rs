//! Exercise the shipped helper over its actual stdin/stdout entry point without claiming a DAC.
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn bridge_negotiates_recovers_from_errors_and_exits_on_eof_or_quit() {
    for quit in [false, true] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_dsd-rust"))
            .arg("gui-bridge")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        for (command, expected) in [
            ("HELLO\t2", "ERROR\t"),
            ("HELLO\t1", "READY\t1\n"),
            ("PLAY\tMissing DAC\t0", "ERROR\t"),
            ("REPEAT\tqueue", "STATUS\tstopped\t"),
            ("QUEUE\t/missing.dsf\t\t", "STATUS\tstopped\t"),
            ("PLAY\tMissing DAC\t0\tNaN", "ERROR\tinvalid start position"),
            ("ARTWORK\t/missing.dsf\t", "ARTWORK\t/missing.dsf\t"),
            ("SEEK_AT\t0\t12.25", "STATUS\tstopped\t"),
            ("SEEK_AT\t0\tNaN", "ERROR\tinvalid seek position"),
            ("DIAGNOSTICS", "DIAGNOSTICS\t1\tstate\tstopped\terror\t\n"),
            ("STATUS", "STATUS\tstopped\t"),
            ("OPEN\t/missing/path/for/gui/test", "ERROR\t"),
            ("STOP", "STATUS\tstopped\t"),
        ] {
            writeln!(input, "{command}").unwrap();
            let mut response = String::new();
            output.read_line(&mut response).unwrap();
            assert!(response.starts_with(expected), "{command}: {response}");
        }
        if quit {
            writeln!(input, "QUIT").unwrap();
            let mut bye = String::new();
            output.read_line(&mut bye).unwrap();
            assert_eq!(bye, "BYE\n");
        }
        drop(input);
        assert!(child.wait().unwrap().success());
    }
}
