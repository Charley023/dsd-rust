# DC-Elite playback investigation

21 December 2026 · DSD256 restart confirmed by listener · DSD512 handoff deployed locally, hardware retest pending

**Physical finding** — A direct DSD256 switch spent 29.498 of 31.873 seconds in four synchronous Core Audio start calls. All four returned status 35. The trace confirms where the time went. It leaves open why the second stream failed to start.

## Physical trace · 21 December 2026

The listener reproduced the failure with the iBasso DC-Elite and the timing build at `33ee7b4`. The second track was a stereo DSD256 DSF recording of the Courante from BWV 1007. Both streams requested two-channel DoP at 705,600 Hz. The app's local playback report at 10:23:26 JST and timing file at 10:25:15 JST share helper PID 60412. The first 127 events agree. The last event in the timing file confirms completion of START_STATUS. The later file timestamp reflects Quit.

| Stage | First play | Direct switch |
| --- | ---: | ---: |
| QUEUE request to reply | 0.016 ms | 310.092 ms |
| START request to completed START_STATUS | 0.750 s | 31.873 s |
| Time inside AudioDeviceStart | 0.601 s | 29.498 s total (92.55%) |
| Result | Status 0 | Status 35 on all four attempts |

The original stream stopped successfully in 14.065 ms. Callback destruction returned 0 in 0.237 ms. The player restored the 44,100 Hz configuration and returned exclusive access before replying to QUEUE. The old stream's cleanup preceded START. From the second QUEUE to the final status, the whole operation took 32.213 s.

| Attempt | Previous release to exclusive request | Previous release to start call | Start call duration |
| --- | ---: | ---: | ---: |
| 1 | 35.330 ms | 398.928 ms | 7.349 s |
| 2 | 306.122 ms | 437.106 ms | 7.400 s |
| 3 | 306.040 ms | 436.139 ms | 7.373 s |
| 4 | 306.042 ms | 437.762 ms | 7.375 s |

All four setups acquired exclusive access, adopted the requested format, bound the callback, prefilled in about 6 ms and passed layout checks. Failed-attempt restoration took 159–166 ms each, rounded to the nearest millisecond. No slow release accounts for the long wait. The reported format and return codes do not establish hardware readiness or DAC lock.

[Output::start](../src/output/stream.rs) checks its two-second deadline after AudioDeviceStart returns. Each refusal had already exceeded that deadline, so there was one call per attempt and no inner callback rebind. [Session::open_retrying](../src/player.rs) then repeated full setup three times. The first failure was known after 7.891 s. The remaining attempts and final reply added 23.981 s. The UI text “busy reconfiguring” is the application's interpretation of status 35.

## Approved restart trial · December 21, 2026

The everyday app now waits until one second after finishing an interrupted exclusive Core Audio session on the iBasso DC-Elite. The player matches the same model-specific UID prefix as the Swift label. The generic interface name alone never selects this policy. Both queue replacement and a restart within the queue use the same per-output deadline. Time spent stopped counts toward the interval. Stop and Quit can cancel the wait, which checks for cancellation every 5 ms. First play, drained streams, compatible continuous joins, shared output and native USB have no added wait.

If a single synchronous AudioDeviceStart call takes at least two seconds and returns 35, exclusive DC-Elite setup ends with the operation, status and elapsed time. This applies even on first play. Brief refusals keep their existing recovery behavior. The app cannot interrupt a call already executing inside Core Audio. One slow failure can therefore still take several seconds. The tradeoff is losing automatic recovery if a later full setup would have succeeded after that slow refusal.

### Simulated playback after the change

The isolated harness under `target/dc-switch-probe/lab/restart` used the Swift player, Rust bridge and worker, synthetic stereo DSF and an in-memory Core Audio substitute. The standard case rejected any setup begun less than 400 ms after release. The thresholds are injected test conditions. No physical device was opened.

| Check | Observation |
| --- | --- |
| Playlist double-click, DSD256 DoP at 705,600 Hz | 10/10 succeeded. Release to exclusive request ranged from 1,000.592 to 1,001.684 ms with a median of 1,000.850 ms. |
| Queue double-click, replay, skip and switch while paused | All opened the requested track on the second stream. |
| Stop followed by another Play | Immediate and 500 ms cases reclaimed at about 1,000 ms. A 1,250 ms pause produced a 1,339 ms gap with no extra second. |
| Stop and Quit during the wait | Completed in 9 and 69 ms respectively, with no second claim. |
| Compatible automatic advance | The same DSD256 DoP stream reported one continuous transition with no release. |
| DSD256 to DSD128, DoP at 705,600 to 352,800 Hz, no injected refusal | New stream opened in each case. Release to claim took 1.810 ms on automatic advance and 1,000.677 ms on a manual switch. |
| Temporary busy response | Three brief refusals recovered in the same setup. |
| Seven-second status 35 with a simulated two-second release requirement | One refused call, clean release and a stopped state. Release to final cleanup took 8.016 s including the trial interval. |
| Different UID with the same interface name, 200 ms release requirement | First reclaim in 5.812 ms. After brief refusals, the existing full retry succeeded after 301.350 ms released. |

The mixed-rate harness originally checked the second track while the first stream was still closing. A later poll verified the new rate. The other-device control originally expected stream 2, but its rejected setup had consumed that ID. The corrected check verifies successful playback on stream 3 after a full retry. Neither check required changes to production code.

### Physical retest

Quit any running player and open the normal Rust in Peace app. Keep the same DC-Elite connection and repeat off. Start a stereo DSD256 track, then double-click another during playback. Repeat a few times and compare with Stop then Play and automatic advance. Record any error and the time on Starting. If the long refusal persists, investigate device readiness before extending the delay. The one-second value is a trial. The original trace establishes the location and duration of the stall only.

## Earlier investigation · pre-trial observations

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

## Initial test plan before the physical trace

Use Stop, wait about one second after the app shows stopped, then Play as a temporary workaround. For a controlled comparison keep the same two tracks, output, connection and repeat setting. Note whether automatic advancement keeps the same stream ID in the inspector, whether queue double-click also fails and how long the failure takes. A successful repeat after waiting without relaunch would narrow the cause further.

Before changing playback behavior, capture monotonic times and results for the last stop, callback destruction, configuration restore, exclusive release, new format and first and last start attempts. Compare successful and failed switches on the physical device. Preserve raw status codes. No callback logging or payload capture is needed.

If rapid reacquisition is confirmed, first trial a bounded, cancellable readiness check for manual restarts on the same Core Audio output. Verify Stop, Quit, paused switches, identical and changed rates, and clean release on failure. Keep automatic gapless transitions and native USB untouched. A global delay or more blind retries would add latency without resolving the cause. Reusing a live stream for manual changes would need separate validation of buffered samples, marker continuity and occurrence identity.

No production changes, deployment, system changes or new physical playback occurred. The isolated trace files and harness are local scratch data under `target/dc-switch-probe/lab`.

## Follow-up · 30 seconds on Starting and successful automatic advance

The listener confirmed that repeat-off automatic advancement between DSD256 tracks works on the DC-Elite. A manual switch can stay on Starting for about 30 seconds before the error. A fifth local report at 10:10:21 JST on December 21 records the same failure opening the DSD256 Sarabande at queue index zero. It contains a completion timestamp only. The interface label in the log is expected because the display alias leaves the raw diagnostic name intact.

A successful automatic transition supports investigating the manual restart path first. It does not identify which operation is slow. For a playlist double-click, Swift sets Starting in `playIndex` after the replacement QUEUE reply. Teardown during that QUEUE precedes the indicator. A retained occurrence can instead finish inside START. Failed setup cleanup is included in both paths. Each two-second deadline is checked after a synchronous start call returns. Opening the reader, setting formats, prefilling, system call time beyond the deadline, and cleanup can all add time. The four retry windows and three 300 ms pauses alone account for only 8.9 seconds.

### Timing probe verification

The separate diagnostic copy records monotonic timestamps in memory on the command and worker threads. It measures the original operations and makes no new device requests. The last 1,024 events are available with the usual local failure report and in a separate private `DC-timing-*.log` on orderly Quit after Core Audio setup. The standalone timing file contains no track paths, device UID or audio payload. The ordinary failure report still includes the track label.

Two deliberately injected cases produced the same final error on the isolated mock. Each began with a successful DSD256 DoP stream and a direct switch. The intervals below run from START receipt to the completed START_STATUS reply.

| Injected delay | Observed time | Measured difference |
| --- | ---: | --- |
| Seven seconds per refused start call | 29.002 s | Four refusals, longest call 7.005 s |
| Five seconds per failed setup's exclusive release | 29.106 s | 156 refusals, longest start 105 µs, four releases around 5 s |

These are controlled examples. Neither timing was observed on the physical device. A fixed delay or timeout change remains premature.

### Original trace procedure · completed

Quit the normal player first. Open `target/DC-Elite-Trace.app`, which uses the same playlists and preferences. Select the DC-Elite, start a DSD256 track and double-click a second one while the first is playing. Let the error or successful switch complete and quit normally. Check the newest `DC-timing-*.log` in the player's existing log folder. Compare the two START sequences, including the last successful release, setup attempts, start-call durations, status values and time spent restoring the output. Return to the normal app after this check.

The timing-only source is saved separately at `33ee7b4` in `local-checkpoints/dc-elite-trace.bundle`. The diagnostic build passed 186 Rust unit and four bridge tests, the Swift suite, packaging and strict signing. The everyday app, production source, USB acquisition and baseline executable remain unchanged.

## DSD512 native USB investigation · December 21, 2026

The listener confirmed the direct DSD256 switch now works on the DC-Elite. DSD512 uses a separate transport. The two affected Chopin DSF headers describe stereo DSD at 22,579,200 bits/s per channel. DoP would require 1,411,200 frames/s. The player selected native USB, which would carry 32 bits per channel at 705,600 frames/s.

Five local reports from 10:55 through 11:05 JST across four helper processes show the player identified the DC-Elite, passed the native descriptor channel and packet-capacity checks, then failed to acquire both required interfaces before native clock setup or streaming. The latest report at 11:05:27 matches the screenshot, with 675 polls in the last 1.5-second window. This count describes the final attempt only. It does not count actual interface opens. The snapshot taken afterward still showed a VIA Labs USB hub and the macOS USB audio service on both interfaces. That snapshot cannot establish the connection topology or ownership at the instant of failure.

The summary about losing four re-enumerations to another process is more specific than the recorded evidence. A failed device open can skip the re-enumeration request, and a timeout can mean no matching service, interface discovery failure, incomplete ownership or refused opens. The old messages collapse those cases. Increasing a timeout or changing acquisition behavior is premature.

### Separate native diagnostic build

The diagnostic copy at `target/Native-USB-Trace.app` was built from the isolated local checkpoint `7eac317` based on `ff5ae66`. It records the USB location at discovery, raw return values, control and streaming results separately, and monotonic first and last observation times per attempt. These additions can affect timing. It preserves the existing acquisition decisions, retry limits, release path and audio data. The old Core Audio timing copy does not collect these details.

Quit other player copies and use the diagnostic app for one explicit attempt with the same DC-Elite and DSD512 DSF recording. Let the result appear and quit normally. If available, compare with the RU7 using a previously successful native DSD256 DSF recording in a separate run. The diagnostic app uses the usual playlists and preferences. The player writes private `Native-USB-*.log` files under its usual log folder. A successful acquisition may remain in memory until Stop or Quit. No need to send the music files. The header identifies the device, source rate and location without a serial number or track path. Normal application error reports remain separate.

Pending hardware evidence, compare the number of actual re-enumeration calls, matching-service availability, time to first open for each interface, exact status codes and whether the player ever holds either interface. The trace does not identify the owner of a refused interface. A successful claim by itself does not demonstrate successful native streaming or bit-perfect output.

### Physical native trace · 11:20:53 JST, December 21

The v1 trace and failure report share helper PID 74655 and were written 11 ms apart. The listener selected the Grande Valse Brillante from Shaping Chopin, stereo DSF at 22,579,200 Hz on the iBasso DC-Elite. The native candidate reported control 0, streaming 1, alternate setting 4 and a 776-byte maximum packet. Discovery recorded VID/PID 2fc6:f0b5 at location 0x03120000. That location maps to the VIA Labs USB 2.0 hub in the observed registry. This test does not isolate the hub as a cause or establish the route used for the earlier direct test.

All four device opens and re-enumeration requests returned success. The claim lasted 6.212681 seconds with zero dropped observations. The following times are milliseconds from the return of each re-enumeration request. Device ready means the player obtained an IOKit device reference. It says nothing about exclusive access. The two open columns indicate the start of the first open call for each interface.

| Attempt | Device ready | Control open | Streaming open | Polls with both interfaces found |
| --- | ---: | ---: | ---: | ---: |
| 1 | 7.707 | 29.695 | 32.371 | 737 |
| 2 | 11.948 | 34.976 | 39.828 | 678 |
| 3 | 24.820 | 36.073 | 39.029 | 718 |
| 4 | 24.312 | 38.106 | 40.834 | 691 |

Of 2,840 polls, 16 found no matching device service. In all remaining 2,824 polls, both USBInterfaceOpen and USBInterfaceOpenSeize on each interface returned 0xe00002c5, or 11,296 exclusive-access refusals. The held mask was always zero. The local macOS SDK headers IOReturn.h and IOUSBLib.h identify kIOReturnExclusiveAccess. The registry showed usbaudiod on both interfaces afterward. The trace cannot assign ownership during the attempts. Clock programming, alternate-setting selection and audio transfer never began.

**Next decision.** The first control open started 11.253–23.028 ms after the device reference became available. The current evidence cannot separate IOKit blocking from application work in that interval or establish when either interface was free. Longer retry windows are unsupported by the trace. The separate v2 diagnostic copy at the same path (checkpoint 9ef4874) records ordered setup steps during the first polls. Compare a direct DC-Elite DSD512 run with a known-good RU7 native DSD256 run on the same port if available. Select each output explicitly. Quit normally after each test. No production change proposed until these timings narrow the cause.

## Native DSD512 switching · December 21, 11:28–11:29 JST

The listener reported audible playback after starting fresh and failure after double-clicking another track. The v2 traces cover the same DC-Elite at location 0x03120000, stereo DSF at 22,579,200 Hz and the native USB path. The location corresponds to the previously observed VIA Labs hub path. No RU7 run was required to observe the successful acquisition.

| Helper and trace | Acquisition | Evidence |
| --- | --- | --- |
| 77118, 0 | Success in 108.249 ms | Poll 7 opened streaming while control was unavailable. Poll 9 opened control, 15.711 ms after streaming opened. |
| 77118, 1 | Failure in 6.206 s | The Nocturne, queue index 0. Four unsuccessful attempts. |
| 77118, 2 | Failure in 6.208 s | Grande Valse Brillante, queue index 0. Four unsuccessful attempts. |
| 77199, 0 | Failure in 6.213 s | First recorded claim by a new helper. Same Grande Valse Brillante. |

Successful trace files can be flushed at Stop or on error, so their file timestamps do not give playback duration. Across the three failed claims, all 12 re-enumeration requests succeeded. In 9,074 of 9,120 polls the device was available. Both interfaces rejected every normal and fallback open with exclusive-access status 0xe00002c5. No trace rows were dropped. The first control iterator took 32.995 ms in the successful run and 8.762–23.969 ms across the failed attempts. The slower successful case weakens the idea that reducing iterator time alone would guarantee a claim. A fresh app process cannot guarantee success.

### Why playlist and queue double-clicks differed before the fix

The Swift playAlbum action replaces the queue with the selected movement and the rest of its album. If that removes the active occurrence, the Rust EditQueue command calls stop_playback, which releases the USB claim. START arrives separately. The requested track must acquire the DAC again. The playback logs record that renewed claim, but do not record the gesture itself. Double-clicking within the active Queue or using Next calls playIndex without replacing the queue. The worker can pass the held DAC from the previous native session to its successor via start_at. The stream restarts and manual changes have no gapless guarantee.

An isolated harness under target/dc-native-switch ran the existing Swift Player, Rust bridge and worker, synthetic stereo DSD512 DSF files and the native feeder. Simulated output accepted the first claim and refused a second. In three trials per action, playlist double-click and explicit Stop followed by another selection released and retried, producing the injected error. Queue double-click and Next started the requested second stream with one claim, then released at shutdown. These are software checks of control flow. No audio was sent and the simulation cannot measure real acquisition reliability.

### Original proposal

For a manual album switch during native playback on the same output, submit the replacement queue and requested start together via the worker's existing load operation. Preserve queue order and occurrence identity. Keep ordinary queue removal, Stop, Quit, errors and changed outputs on the release path. Verify cancellation, duplicate recordings, failed opens, paused switches, repeat and transitions to Core Audio. This avoids an unnecessary second claim without changing how the first claim works. Initial acquisition failures remain a separate issue.

### Native handoff implementation and software verification

The everyday app now sends START_QUEUE for an album or playlist double-click during playing or paused native DSD on the same selected output. Rust uses the existing worker Load path. Finishing the old stream can return the DAC directly to the next native session. The new stream has a new stream ID. Manual selection does not promise sample continuity. Initial USB acquisition, automatic joins and the DSD256 Core Audio restart policy are unchanged.

A failed or cancelled request leaves Swift able to reinstall the last confirmed queue. An acknowledged replacement preserves the chosen movement and the remaining tracks of its album. Normal queue edits, changed outputs and explicit Stop retain their release behavior. The existing worker releases the claim on opening errors and hands it back when the next format requires Core Audio.

The isolated harness under target/dc-native-switch/after used simulated output that grants only one native claim per helper. Five fresh trials of playlist double-click played the second synthetic stereo DSD512 DSF at 705,600 native frames/s. A separate process performed seven consecutive switches on a single claim. Queue selection, Next, replay and paused switching also succeeded. A missing file, cancellation and Quit released the claim. DSD512 to DSD256 released USB before DoP at 705,600 Hz. An explicit Stop followed by Play required a second claim and correctly returned the injected refusal. The harness verifies session ownership and state only. It cannot verify analog output, actual DAC lock or real-world acquisition probability.

The next hardware check uses the normal app. After native playback begins, double-click a different DSD512 movement in the playlist without pressing Stop. Repeat in both directions. Record a first-start failure separately. The change removes a redundant acquisition during a switch. The original intermittent first-claim problem remains open.

## First play after relaunch · December 21, 18:56 JST

The normal helper at 22ef5cb reported an opening failure on the first Chopin waltz at 18:56:16 JST. The report from helper 13377 matches the screenshot's 702 polls in the last window. The previous helper 13287 reported two missing paths on Arion and later two native acquisition failures with 688 and 699 polls. Both referenced DSF headers were readable again at 22,579,200 Hz during inspection. The 702-poll report reached native acquisition. These ordinary reports do not contain the per-call timing and raw results collected by the v2 diagnostic copy.

A scripted helper recorded the same commands and arguments from the pre-handoff and updated Swift drivers through the first successful status. Both sent QUEUE, REPEAT and START. Only the subsequent album switch used START_QUEUE on the updated driver. The installed helper hash matches the deployment record. The earlier v2 trace for helper 77199 already showed a failed initial claim before 22ef5cb. There is no evidence that reverting the handoff would address this symptom.

The v2 traces also expose repeated work. In the first poll with interfaces on each attempt, the control search encountered streaming interface 1 after failing to open control 0. It discarded that reference and enumerated again to open streaming. From the first GetInterfaceNumber result for 1 until its first open, the interval was 0.463 ms on the successful attempt and 1.042–2.408 ms across the 12 failures. These are intervals within the earlier diagnostic runs. The success and failures do not prove a timing threshold. The slower lookups may themselves reflect contention.

A controlled experiment could try each required interface as it is encountered in a single enumeration on the DC-Elite. Compare initial claim outcomes and times against the v2 baseline. Verify partial handback, cancellation, failure cleanup, changes of output, repeated starts and shutdown before considering deployment. Do not increase the retry count or change device ownership outside an explicit playback request.

## Universal test results · December 21, 19:14–19:16 JST

The listener reports working DSD256 DoP on the iBasso DC-Elite. The screenshot shows a different recording selected for native DSD512. These paths both use 705,600 frames per second for the tested source rates, but DoP carries 16 DSD bits per channel per frame through Core Audio and native carries 32 over directly claimed USB interfaces. DSD512 DoP would require 1,411,200 frames per second. No conversion or transport override is indicated.

The installed test helper matches f0df86e's recorded SHA-256. Five failure reports from the single-pass implementation show two stereo DSF tracks from Shaping Chopin at 22,579,200 Hz. Each ended during opening after four attempts. Both interface roles last reported exclusive access denied (0xe00002c5) in the final window.

| Local time | Helper | Recording | Final window polls |
| --- | --- | --- | ---: |
| 19:14:21 | 22310 | Grande Valse Brillante | 759 |
| 19:14:41 | 22310 | Grande Valse Brillante | 735 |
| 19:14:49 | 22310 | Nocturne | 735 |
| 19:14:57 | 22310 | Grande Valse Brillante, screenshot match | 649 |
| 19:16:43 | 22462 | Grande Valse Brillante | 726 |

These reports record failures only. They do not establish the total number of playback requests, the number of actual device resets, the result of every open or the owner at failure. Clock configuration and native stream startup cannot proceed without both interfaces. Keep the test build separate. No RU7 result or new verification of track switching follows from these reports.

### Read-only follow-up

The current I/O Registry shows the DC-Elite at 0x03120000 below a USB 2.0 hub. All five earlier detailed USB traces, including the successful run, recorded that same location. The new ordinary failure reports have no location field. The later snapshot shows usbaudiod associated with both audio interfaces. This is insufficient to assign the failures to the hub or a specific client. The macOS unified log was unavailable in the sandbox.

A local read-only IOKit probe in target/universal-dac/target/review/failed-claim in the parent workspace enumerated IOUSBHostInterface children of the existing device using IORegistryEntryGetChildIterator. All 100 reads identified audio interfaces 0 and 1 and separate HID interface 2. Median lookup time was 69.6 microseconds, with a 95th percentile of 87.5 microseconds. No device was opened or reset. This measures an already attached device. It cannot predict visibility or access during re-enumeration. In the earlier v2 traces, the first streaming open began 41.505 ms after re-enumeration returned for the successful claim and 31.033–42.307 ms for failures. Elapsed time alone does not separate outcomes.

For a controlled comparison, quit both players, connect the DC-Elite directly to the Mac if possible, and use the same Universal-DAC-Test.app and first Chopin waltz. Select the output again if the UID changed. Record three independent starts, pressing Stop between successes. Record a direct track switch separately once playing. If direct starts still fail, investigate interface publication relative to the first open during re-enumeration before changing retry limits or deploying another build.
