# dsd-rust and Rust in Peace 0.1.8

Engineering review · 30 December 2026 · macOS arm64 · build 17

**Keep the fork. Fix native queue edits first.** The original engine supplies useful, well-tested DSD primitives. The fork has already fixed consequential reader failures. Its most important remaining playback defect appears when a live queue edit forces the native reader to discard prefetched audio. I found no comparable failure in ordinary, uninterrupted album playback.

## What was compared

- [xenide/dsd-rust at 1701fd0](https://github.com/xenide/dsd-rust/tree/1701fd01eddad49dfdc75bb3226f26e2476abf91) was both the fork point and the head of upstream `dev` when checked. There was no newer work on that branch to merge.
- [Rust in Peace v0.1.8 at 97f5381](https://github.com/Charley023/rust-in-peace/tree/97f5381957110536d81083be4667514a0aff0f65) had the same Git tree as local `46e15a9` (`bbc861abb445f9ae2ad9eeb293443bfaa9925093`). Source locations below refer to that tree unless marked upstream.
- The Rust source and manifest differ across 37 files, with 10,213 additions and 1,246 deletions including tests. The sample types, DoP framing, native packing, Core Audio encoding and USB descriptor parser remain identical in `src/audio.rs`, `dsd.rs`, `dop.rs`, `native.rs`, `output/encoding.rs` and `output/usb/descriptors.rs`. Sequencing, cancellation, reader validation, the persistent worker and USB scheduling have substantial fork-specific behavior.

### What the fork already fixed

In a stereo DSF declaring 64 bits per channel with an eight-byte channel stride, I provided only the left channel, immediately followed by an ID3 tag at offset 100. **Upstream returned the first four tag bytes as right-channel audio** (`49 44 33 03`). Build 17's source rejected the file before playback. See upstream `src/reader/dsf.rs:148–174` and [the current bounds check](../src/reader/dsf.rs#L119-L150). Replacing the reader with upstream would reintroduce this defect.

The current tests cover other earlier failures, including SACD seeks into shared sectors, incomplete DST frames, FLAC/CUE boundaries and interrupted device setup. The [earlier review](PLAYBACK_ENGINE_REVIEW.md) describes an older release. The [development record](DEVELOPMENT_STATUS.md) also reports a previous offline comparison of 21 stereo DSD64 SACD tracks with matching DSFs, with zero differences over 65,750,630,400 bits. The DSFs' independent provenance is unknown. DST completeness checks in `src/reader/sacd/dst.rs:405–450` cannot detect arbitrary bit corruption. Keep distinct reference recordings with independently verified output for future decoder changes.

## 1. Native queue edits can replay audio

**Priority 1 · fork-specific · reproduced in debug and optimized software tests.** This affects a change such as Play Next when the old successor has already been read and the edit invalidates it. Simply playing the album in order does not invoke this path.

[Playback::edit](../src/player.rs#L869-L885) takes its restart point from completed frames. [Sequence::edit](../src/sequence.rs#L168-L202) requests a refill when the prefetched order is stale. [NativeSession::reposition](../src/output/usb/session.rs#L369-L398) seeks back and flushes. The [USB engine](../src/output/usb/stream.rs#L198-L209) discards queued bytes and clears the frame counts in outstanding slots. That cannot recall the bytes already submitted to USB. [Completion](../src/output/usb/stream.rs#L341-L369) normally advances progress only after a successful transfer. Up to 64 four-millisecond transfers can be scheduled at once.

**Reproduction.** Create three distinct 700 ms stereo DSD256 DSFs using the sequence fixture with seeds 1, 2 and 3. Prefetch A then B into the 1.5 s reader buffer. Mark 35,280 native frames completed (100 ms). Retain the next block from the actual output fill routine as pending. Insert C between A and B with occurrence map `[Some(0), None, Some(1)]` and repeat off. After the flush and refill, compare the next audio block with the retained block. Repeat without an edit.

| Nominal pending time | Bytes compared | Insert C | Unchanged queue |
| ---: | ---: | --- | --- |
| 4 ms | 11,288 | Identical | Different |
| 128 ms | 361,264 | Identical | Different |
| 250 ms | 705,600 | Identical | Different |
| 256 ms | 722,528 | Identical | Different |

The 250 ms case ran in both profiles. The full sweep ran optimized with whole native frames rounded down. All runs reported **zero underrun frames**. The test used the real sequencer, feeder, ring, seek and fill code. Retained bytes modeled outstanding transfers without IOKit, physical slots, USB feedback or a DAC. This establishes duplicate data at the software output boundary. The audible duration, any intervening silence and frequency on real devices remain unmeasured.

**Fix and acceptance.** Track the last source sample committed to submitted output separately from completed progress. Preserve that prefix and replace only audio still under software control. Apply the edit at a synchronized boundary. If B has already started in submitted data, define a late edit to take effect after that committed occurrence. Keep the existing scheduling margin. Reducing it would only narrow the problem window.

Test concatenated channel payloads against an independent A–C–B reference with zero, one and 64 transfers outstanding. Include an edit spanning the boundary, repeated copies of the same track, repeat changes, partial packing words, pause, seek and stop. Assert the audible occurrence and counters as well as the bytes. Run the equivalent DoP control and check marker continuity. Until fixed, set the next track before the closing seconds of a native track where practical.

## 2. A CUE sheet can substitute the wrong recording

**Priority 1 for mixed CUE folders · inherited name comparison exposed by recursive import · reproduced with the packaged build 17 helper.**

Create `album/01.dsf` at DSD64 and `album/Disc2/01.dsf` at DSD128. Importing the parent returns both. Add `album/Disc2.cue` containing the following and import again.

```text
FILE "Disc2/01.dsf" WAVE
  TRACK 01 AUDIO
    INDEX 01 00:00:00
```

The helper returned the CUE track and the nested DSF, both at 5,644,800 Hz. The 2,822,400 Hz recording disappeared from the selection. Even selecting the parent DSF individually resolved to the nested track. The helper stayed stopped. The source files were untouched.

[Sheet::tracks_in](../src/reader/cue.rs#L120-L135) compares only the filename. [Directory discovery](../src/reader/mod.rs#L337-L357) and [recursive import](../src/bridge.rs#L151-L188) can then represent the same audio under separate CUE and DSF identities. Resolve each FILE relative to the sheet and compare full file identities. Collect coverage across the selection before emitting ordinary tracks. Preserve separate CUE ranges, intentional duplicate imports and the ability to import an unrelated same-named file. Test overlapping roots, case-sensitive volumes, aliases and missing targets. Ordinary DSF folders without CUE sheets avoid this trigger.

## 3. USB compatibility depends on assumptions about the DAC

**Priority 2 · inherited · reproduced with synthetic descriptors in both trees.** I modified copies of the RU7 test descriptor. None of these changes describes an observed fault on a physical RU7 or DC-Elite.

| Change to the test descriptor | Parser result | Consequence |
| --- | --- | --- |
| Insert a programmable clock 8 before clock 5, leaving the terminal linked to 5 | Selected 8 | A successful readback can confirm the wrong clock. |
| Change output endpoint `bInterval` from 1 to 2 | Identical accepted configuration | The scheduler continues to assume 8,000 service opportunities per second. |
| Set high-speed `wMaxPacketSize` to `0x0a80` | Treated as 2,688 bytes | Two 640-byte transactions allow 1,280 bytes per service interval. The capacity check overestimates bandwidth. |

See [descriptor selection](../src/output/usb/descriptors.rs#L166-L269), [pipe discovery](../src/output/usb/device.rs#L572-L621), [scheduling](../src/output/usb/stream.rs#L25-L35) and the [USB 2.0 specification, sections 5.9 and 9.6.6](https://www.alsa-project.org/files/pub/datasheets/usb/usb_20.pdf). Follow the streaming terminal to its clock source. Cross-check the active pipe's service interval and capacity before writing. Reject unsupported layouts explicitly. A four-byte RAW_DATA subslot by itself does not establish that every device accepts the bit order in `src/native.rs:14–34`.

**Device identity.** The GUI checks the Core Audio UID. Initial USB discovery still accepts a substring in either direction. Both trees matched “Studio DAC” to “Studio DAC Pro”. The fork rejects multiple matches and duplicate vendor/product pairs and tracks location during reacquisition. A single partial match remains possible. Bind the selected output to a physical USB identity before claiming it. Use that identity for rate probes too. Test two similarly named devices and a disconnect between selection and Play. No wrong-device playback was observed. See `src/bridge.rs:599–604`, `src/output/usb/device.rs:62–65`, `src/output/usb/session.rs:149–189` and `src/player.rs:380–400`.

## 4. Core Audio needs a live layout check

**Priority 2 · inherited · reproduced by injecting an unexpected callback layout.** The player verifies the format at startup. If a stereo stream later receives a mono [AudioBuffer](https://developer.apple.com/documentation/coreaudiotypes/audiobuffer), [IoContext::fill](../src/output/stream.rs#L102-L168) reserves stereo frames but writes according to the callback channel count.

Given stereo pairs `(1111, 2222)` and `(3333, 4444)` in hex, a six-byte mono DoP buffer received `11 11 05 22 22 fa`. It treated the first right channel as the next left sample, consumed both stereo frames and recorded zero underruns. This occurred in both trees. The test did not establish that macOS delivers this transition on either target DAC.

Validate the negotiated stream index, channel count and byte alignment before consuming anything. Keep valid extra output channels supported. On a mismatch, signal the worker to stop and release cleanly without allocation or logging in the callback. Test missing streams, shorter layouts, partial frames and legitimate wider layouts.

**Transport choice.** Advertised and probed DoP rates use a fixed 44.1 kHz family list. A 3,072,000 Hz source is labeled DSD64 but needs a 192,000 Hz carrier absent from that list. The initial rate check also omits channel count, which final selection checks later. Derive the exact supported carrier and channel requirement from the source or report a precise limitation. A busy device should never cause a blind native claim. See `src/output/stream.rs:235–299,779` and `src/player.rs:380–400,780–834`. Standard 2,822,400 Hz DSD64 is covered.

## 5. Reliability and release checks

- **Fix CI with the first regression.** [CI](../.github/workflows/ci.yml) runs on pull requests and pushes to `dev`. A direct push to `main` misses it. The workflow's strict Clippy invocation failed locally at `src/reader/sacd/dst.rs:386` with `needless_range_loop`. The documented allowance passes. Align both commands, address that loop with DST reference tests, and run locked Rust, Swift and standalone checks on the release branch. The lint failure alone implies no decoder fault.
- **Restore device state carefully.** At `src/output/stream.rs:857–894`, nominal-rate readback can disagree yet rollback succeeds if the setter returned success. Verify the observed result after settling. At lines 690–748, restore the prior default output only if the app still owns the change. Exercise a manual output switch during playback.
- **Bound input-driven work.** Validate rate and buffer sizes before allocating the native ring (`src/output/usb/session.rs:264–310`). Bound DFF PROP and DIIN bodies and reject incomplete channel groups (`src/reader/dff.rs:48–53,103,133–165`). Test clock range membership without expanding every possible step (`src/output/usb/device.rs:1172–1204`). These are code inspection findings. No resource exhaustion was observed.
- **Keep teardown on one owner.** A second Ctrl+C in CLI play can release native interfaces from the signal thread while streaming may still be active (`src/main.rs:179–192`, `src/output/usb/device.rs:677–704`). Serialize release through the owner and test repeated interruption. This concern is specific to the CLI path. The GUI bridge does not install that handler.

## Where performance work would help

Optimized local tests on Apple Silicon, median of three runs for four seconds of audio per run.

| Work timed | Median wall time | Speed relative to playback |
| --- | ---: | ---: |
| Stereo DSD512 DSF, read, normalize, join and pack native frames | 13.54 ms | 295× |
| Stereo DSD256 DSF, read, normalize, join and prepare DoP payloads | 7.43 ms | 539× |
| Stereo DSD64 DST, decode 300 frames | 107.91 ms | 37× |

DSF used two cached, two-second LSB-first synthetic files with 4,096-byte blocks. The benchmark checked frame count and ending track index. Separate tests compare the payloads. The DoP timing ends before Core Audio marker insertion. DST repeated the same predictor fixture, so it cannot characterize worst-case discs. These are throughput measurements. They exclude cold storage, USB deadlines, DAC acquisition and time to first sound.

**Measure cold starts and long stalls first.** Playback opens the recording for its format, then opens it for the sequence. Resuming can open it again. Each DSF open can read up to 8 MiB of ID3 data even when artwork is unused. See `src/player.rs:780`, `src/sequence.rs:75–84,433–446` and `src/reader/tags.rs:131–146`. Compare time to first audio, bytes read, slowest read and minimum buffer depth on internal storage and external storage, with and without large covers. Reuse a prepared reader where safe and defer unused tags if measurements support it. Preserve cancellation and revalidate files replaced by metadata edits. Leave the decoder arithmetic and USB window alone unless timing traces justify a change.

## Verification and handoff

- On macOS arm64 with Rust 1.100.1, locked offline debug and release tests each passed 267 unit and 5 integration cases. Coverage included DSF, DFF, SACD/DST, FLAC, CUE, PCM, per-channel joins, DoP markers, seeks and cancellation. Formatting, documented Clippy, Swift playlist and metadata checks and strict signature verification passed.
- Pristine upstream's locked offline tests required uncached `fastrand 2.5.0`. In a separate copy, replacing only the test temporary-directory dependency and imports with the project's local test helper let 138 upstream tests pass. Production source stayed unchanged. Additional probes ran in disposable copies. The CUE test used the staged arm64 build 17 helper directly.
- No listener recordings, live DAC, physical USB capture or new installation were used. No release binaries or playback source changed. The [test plan](TESTING.md) remains applicable.
- **Next release order.** First add the native queue regression and preserve the audio already submitted to USB, then fix CUE identity separately. Add the live callback guard and USB descriptor tests before claiming wider compatibility. Test a late insertion and an uninterrupted control on RU7 native DSD256 and DC-Elite native DSD512. Verify the actual transport in the worker snapshot. Repeat with DoP where available, including stereo SACD/DST DSD64 at 176.4 kHz. Include long pause/resume from external storage, Stop, Quit, disconnect and release back to a second player. Record listening, signal lock, captured bytes and software counters separately.
