# DC-Elite playback investigation

21 December 2026 · Installed build f3b0f8e · Investigation only

**The leading suspect is the rapid teardown and reopening of the Core Audio output during a manual track change.** The player makes this transition even when both tracks have identical formats. A second start can fail while the device is reconfiguring. The exact reason the physical DC-Elite refuses that start is still open.

## Evidence from the Mac

The listener reports successful first play after relaunch, successful Stop followed by another Play, and failure when double-clicking another track during playback. The Cayin RU7 works for the listener. Its previously verified native DSD256 path differs from the DC-Elite's Core Audio path.

Four application reports from December 20–21 recorded a failure during opening with “the audio device is busy reconfiguring”. The two affected playlist entries both describe stereo DSF at 11,289,600 Hz (DSD256). The reports predate the display-label update. They record the attempted track and final error, without the preceding gesture, complete status history or exact negotiated hardware state. No claim is made that all four followed the same action.

The only source of this error in the player is status 35 at the deadline of `AudioDeviceStart` in [stream.rs](../src/output/stream.rs). This is the Core Audio start stage, after format checks and prefill. DSD256 on that path uses DoP at 705,600 Hz. The name “Primary Play Interface” is an interface string. The bridge resolves the output by UID. The label adjustment leaves this process intact.

## What a double-click changes

1. A playlist double-click calls `playAlbum` in [Player.swift](../macos/Player.swift). It replaces the queue with the selected track and the rest of that album section. If the playing occurrence drops out, `EditQueue` in [engine.rs](../src/engine.rs) closes the old session while handling QUEUE. The bridge waits for that command before replying.
2. If the old occurrence survives, or the listener double-clicks inside the queue, `start_at` finishes the previous stream immediately before opening the requested one. The worker serializes these operations. The tests found no competing Swift starts.
3. [Session::finish](../src/player.rs) sends 150 ms of closing silence **before** stopping. This gives no settling time after release. Core Audio cleanup stops the callback, destroys its binding, restores the original configuration and gives up exclusive access. The physical layout has a wait. The later nominal rate, virtual format, mixing and exclusivity changes have no combined readiness check. Callback destruction status is ignored. A failed or delayed teardown remains possible.
4. Starting another track on the same output reuses the worker. Explicit Stop also retains that worker. Manual Stop adds an acknowledged command and time between gestures. A compatible natural boundary instead keeps the existing stream and DoP marker sequence.

## Isolated reproduction

An isolated source copy ran the Swift Player, Rust bridge and worker, DSF reader, DoP callback and original retry loops. A simulated Core Audio device accepted an exclusive stereo 24-bit 705,600 Hz layout and restored a synthetic 48 kHz idle configuration. Output went only to memory. The simulated device used synchronous format writes, no competing audio client and a 3,528-frame callback. No hardware was acquired or measured.

| Action with compatible stereo DSD256 tracks | Median time from release to new exclusive request | Median time from release to successful start | Result |
| --- | ---: | ---: | --- |
| Double-click another playlist track | 6.1 ms | 12.1 ms | 10/10 opened stream 2 |
| Double-click another queue track | 1.6 ms | 7.5 ms | 10/10 opened stream 2 |
| Stop and issue the next double-click programmatically as soon as idle | 12.1 ms | 18.3 ms | 10/10 opened stream 2 |
| Automatic advance | No release | No restart | Stream 1 continued, one join |

All 30 timed manual runs stopped and destroyed the previous callback before requesting the next stream. The timings describe the test harness. The Mac's live Core Audio endpoint was unavailable to the sandbox. A hardware-ready signal cannot be inferred from a successful mock teardown.

### Why retries can still fail

The player rebinds the callback approximately every 50 ms for up to two seconds per setup attempt. After status 35 at the deadline it tears down, waits 300 ms and tries a full setup again, up to four attempts. Four such timeouts account for at least 8.9 seconds before other work. A significant part of this time is spent holding the device.

| Simulated refusal | Observation |
| --- | --- |
| Refuse starts for the first 120 ms after release | Three refusals, then recovery without a second setup |
| Reject a whole setup if reclaimed in under 200 ms | First setup failed, second succeeded after 305 ms released |
| Reject a whole setup if reclaimed in under 400 ms | Direct switch and immediate programmatic Stop/Play both failed after four setups. The direct switch had 156 refused starts. Stop followed by a half-second wait succeeded. Natural advance remained uninterrupted |

The 200 and 400 ms thresholds were deliberately injected. They are **not DC-Elite specifications**. This demonstrates one way to produce the reported sequence. A simple short busy interval alone was insufficient. A stale callback, pending driver change or another Core Audio client could also produce a refusal.

## Next decision

Use Stop, wait about one second after the app shows stopped, then Play as a temporary workaround. For a controlled comparison keep the same two tracks, output, connection and repeat setting. Note whether automatic advancement keeps the same stream ID in the inspector, whether queue double-click also fails and how long the failure takes. A successful repeat after waiting without relaunch would narrow the cause further.

Before changing playback behavior, capture monotonic times and results for the last stop, callback destruction, configuration restore, exclusive release, new format and first and last start attempts. Compare successful and failed switches on the physical device. Preserve raw status codes. No callback logging or payload capture is needed.

If rapid reacquisition is confirmed, first trial a bounded, cancellable readiness check for manual restarts on the same Core Audio output. Verify Stop, Quit, paused switches, identical and changed rates, and clean release on failure. Keep automatic gapless transitions and native USB untouched. A global delay or more blind retries would add latency without resolving the cause. Reusing a live stream for manual changes would need separate validation of buffered samples, marker continuity and occurrence identity.

No production changes, deployment, system changes or new physical playback occurred. The isolated trace files and harness are local scratch data under `target/dc-switch-probe/lab`.
