# Phase 6.4 playback lifecycle verification

December 23, 2026 · Apple silicon · macOS 27.3.1 · Rust 1.100.1 · Apple Swift 6.4.4

**Software passed. Hardware acceptance is pending.** This work addresses [findings 5 and 6](PLAYBACK_ENGINE_REVIEW.md) under the feature freeze. The verification used disposable files, simulated devices and isolated log and playlist stores. No test audio went to a physical output.

## Provenance

The isolated checkout came from the complete Phase 6.3 bundle at `cf11ee0` on `macos-gui`, including `c38801f`. The initial debug run passed 220 unit and 4 integration tests. The first regression commit `d6f222e` is intentionally a failing test stage. It includes tests requiring the subsequent injection hooks. Use implementation `7b4bf96` plus the documentation checkpoint for development. The stale primary branch at `b085f07` was never used for builds.

## Finding 5 · Where the wait occurred

The Swift serial queue previously waited for a full response before writing the next request. The Rust dispatcher also read stdin only after finishing media work or waiting for the worker. A seek could then wait indefinitely for a feeder holding the source mutex or for the decoder itself. The existing feeder join timeout applied only after teardown began.

The times below are observations on this host. A FIFO writer or gate held the operation open independently of the command. A 750 ms timeout means the old path still needed the test to release storage. The Swift helper deliberately waited up to one second for the next command and sent two replies in one write. The stages overlap and their times should not be added.

| Path and endpoint | Before | Phase 6.4 |
| --- | --- | --- |
| Swift playing seek to Stop, including scripted helper exit | 1,071 ms, seek timed out | 76 ms in full run, 10 ms in an earlier run |
| Swift paused seek to Quit and failure reply | 1,072 ms, lost release error | 1.2 ms in full run, 2.5 ms earlier |
| Helper ARTWORK to stopped STATUS | ≥750 ms | 6.24 ms |
| Helper MEDIA_INFO to BYE | ≥750 ms | 6.23 ms |
| ARTWORK to SEEK_AT acknowledgement, idle helper | ≥750 ms | 6.25 ms |
| DETAILS_MEDIA to stopped STATUS | No separate baseline | 6.25 ms |
| Worker replacement while DSF magic read was stalled | ≥755 ms | 6.25–6.39 ms across four DSF replacements |
| Gated successful DSF and SACD opens to cancellation | Existing cancellation path | 6.27 and 6.23 ms, late valid sources dropped |
| Decoder seek to owner cancellation | ≥755 ms with synchronous lock and seek | 6.24 ms |
| Simulated DoP active / paused seek to session close | Blocked before close could start | 155 / 160 ms including the 150 ms tail |
| Cancel prefill with stalled feeder through bounded join | Already cancellable | 212 ms with existing 200 ms join budget and polling overhead |

The replacement test alternates eight DSF and ISO requests. FIFO-backed ISO seeks can fail immediately because a FIFO cannot seek to the master TOC. The separate valid-image gate opens a real synthetic SACD track and holds its successful result until the owner has cancelled. The same gate covers a valid DSF. Neither result can reach output setup. A fake native claim test covers success and failed transition handback. Physical USB shutdown latency remains unmeasured.

### Changes and invariants

- [Backend.swift](../macos/Backend.swift) serializes writes and queues the matching reads in the same order. It buffers any bytes after the first newline. Cancellation still consumes a sent request's reply. An optional final status request and Quit are sent together. A previously launched helper that has died cannot confirm release.
- [Player.swift](../macos/Player.swift) cancels the old operation before sending Stop or Quit, including during seeks. A cancelled operation cannot commit a late transport snapshot, clear a newer busy state or submit a delayed start. A pending operation leaves the last confirmed bookmark available on Quit. Idle active playback still gets a final status query.
- [bridge.rs](../src/bridge.rs) uses one input thread for read-ahead and cancellation signals. Only the dispatcher commits queue changes and emits replies. A separate cover flag lets transport abandon optional artwork. Stop, Quit and EOF interrupt media waits. Protocol version 1, command fields and one ordered response per command remain unchanged. Cancelled work uses the existing ERROR response. A validated replacement supersedes the older start barrier.
- [engine.rs](../src/engine.rs) rotates the cancellation flag for each explicit load. A pending acknowledgement forwards cancellation to the worker before waiting for its ordered result. Retired loads cannot use a later request's flag.
- [player.rs](../src/player.rs) and [native session](../src/output/usb/session.rs) reuse the interruptible reader helper for source locking and decoder seeks. Only source work can outlive the call. The feeder stays parked until the old queue has been flushed. Cancellation checks cover the return race and post-seek prefill. The existing worker owns the output throughout.

An OS call already in progress cannot be interrupted safely here. A blocked reader may retain its thread, file and source or producer buffers until the OS returns. Repeated indefinitely stalled calls can accumulate resources. No abandoned media job owns a DAC. Existing flush, feeder join, tail, HAL and USB shutdown waits still apply. There is no blanket deadline on a driver call or on overall Quit. The app never routinely kills the helper.

## Finding 6 · Core Audio retirement and error propagation

The original stream logged a failed stop, ignored callback destruction status on close and rebind, and freed the client storage in Drop. The injected failed stop left just one state reference where the simulator required two. A failed destroy also allowed another registration. No physical late callback or crash was observed.

[stream.rs](../src/output/stream.rs) now consumes each registration once, silences the state before teardown and explicitly closes the output on startup rollback and session finish. Drop remains an idempotent fallback. A failed rebind preserves the initiating start error. Cancellation during layout validation is checked before Start. A failed DoP probe rollback is distinguished from an unsupported rate. Normal transport selection is unchanged.

| Simulated condition | Verified outcome |
| --- | --- |
| 256 successful registered sessions | One stop and one destroy each. The consumer and callback state references return to baseline. |
| 64 failures before Start | Destroy the registration without calling Stop. Attempt restoration once and retain the layout error alongside the restoration failure. |
| Start refused, then destroy or create fails | Preserve both causes. A failed destroy prevents the next create. A failed create leaves no registration to destroy twice. |
| Stop fails, destroy fails or both fail | The callback client remains live and silenced. Only the fake device, after explicitly quiescing, frees the retained test allocation. |
| Simulated disconnect during shutdown | Preserve reader, stop, destroy and restoration errors. A second close performs no operation. |
| Worker and GUI diagnostics | A typed cleanup failure survives stopped status and Quit. Coalesced stale replies cannot mask the scripted handback error. A dead helper also reports unconfirmed release. |

Restoration attempts cover stream format and settling, nominal rate, virtual layout, configured buffer, mixing, hog ownership and displaced default output where applicable. The tests inject restoration failure at the release boundary. They do not demonstrate that every individual driver property restores on real hardware.

**Safety limit.** Normal reclamation relies on successful HAL Stop for a running stream and successful destruction of the registration, or on a client that was never registered. The installed SDK describes those operations but supplies no proof of callback retirement after failure. On either failure the real helper deliberately retains that client's context, ring consumer and shared state until process exit. The retained storage can accumulate on repeated HAL failures. Do not free it on a timer. If this is observed on hardware, investigate a device-specific confirmation of quiescence before considering any deferred reclamation scheme. No callback ownership redesign was attempted.

## Resource and regression checks

After eight warm-up cycles the release helper performed 128 more blocked ARTWORK → STOP → STATUS cycles. Each cycle opened a temporary FIFO, held its writer until the cancellation and stopped replies arrived, closed it and verified a fresh status. The macOS process information API sampled the helper after each group of 32 and 100 ms of settling.

| Completed cycles | Threads | File descriptors | Resident bytes | Session log bytes |
| --- | --- | --- | --- | --- |
| Warm | 2 | 3 | 6,029,312 | 116 |
| 32 | 2 | 3 | 6,275,072 | 116 |
| 64 | 2 | 3 | 6,307,840 | 116 |
| 96 | 2 | 3 | 6,307,840 | 116 |
| 128 | 2 | 3 | 6,324,224 | 116 |

Median Stop latency was 6.14 ms and maximum 6.24 ms in this run. No reports or pending file remained after clean Quit. Counts recovered, while RSS ended 288 KiB above warm-up. An earlier development run settled near 6 MiB. This cannot establish long-duration memory stability. The measurements cover the idle helper without a live device. The HAL tests separately count registration calls and retained state references. Existing tests cover diagnostic retention and the native feeder's full-ring exit.

All [documented checks](TESTING.md) passed. Both locked offline debug and release runs passed 234 unit and 5 integration tests with no failures or ignored tests. The suites retain DSF, DFF, SACD, DST, CUE, FLAC, PCM, channel order, native and DoP payload, gapless and marker-phase checks. Formatting and all-target, all-feature Clippy passed with the documented existing DST allowance. The macOS build, Swift playlist, status, interruption and crash checks, disposable standalone copy, system linkage, bundle resources, strict deep signature and Git whitespace checks passed. The test app lives only under the isolated checkout's GUI build directory.

For timing reproduction run the following from the isolated checkout after the ordinary suite.

```sh
CARGO_TARGET_DIR=target/gui-build cargo test --release --locked --offline -- --nocapture --test-threads=1 cancelled_valid_opens replacement_interrupts cancellation_during_source active_and_paused_dop cancelling_prefill stop_and_quit_pass
tests/check-playlists.sh
```

## Physical acceptance still required

Use legitimate recordings and ordinary device operations. Keep malformed media, artificial disconnects and injected HAL failures entirely offline.

1. Verify quiet launch, playlist and bookmark restoration, import, device connection and wake. Only an explicit playback action may acquire a device. Check the default output before and after each run.
2. Test RU7 native DSD256, DC-Elite native DSD512 and DC-Elite DoP256 with known DSF albums. Include a supported DST-compressed SACD ISO. Verify transport, DAC indication, channel order, gapless movements and stable stream identity across compatible joins. Pause and resume should keep lock.
3. Exercise active and paused seeks, manual replacement, Stop and Quit during startup and after seeking. Verify the last selection, bookmark and signal path. A failed open must leave the device available or display a concrete release error. Confirm recovery by explicit Play.
4. After natural end, Stop and Quit, check output restoration and access from Apple Music or Pine Player. Include a separate PCM handback smoke test. If an unexpected disconnect occurs during ordinary use, record the original error, cleanup diagnostics and recovery without provoking the fault.
5. Carry forward Phase 6.2 and 6.3 physical reader acceptance. Keep extended endurance and the historical DC-Elite underrun investigation for Phase 6.5. The 128 ms USB window, 500 ms reader buffer, acquisition, enumeration, feedback, payload preparation and gapless sequencing remain unchanged.

The primary checkout status, index, app executables, three DMGs, earlier local checkpoints and both copies of the verified baseline executable were checked against their earlier records. The baseline SHA-256 remains `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`. No install, repackaging, publication or push occurred.
