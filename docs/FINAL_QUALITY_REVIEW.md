# Rust in Peace · Final quality review

**16 December 2026 · Phase 5 · macos-gui · First pass approved and implemented**

[First-pass verification](#first-pass-verification) covers A1–A3 and R1. The original findings below describe the preserved Phase 4 build. Continue to hold final sign-off pending the outstanding findings and desktop and hardware checks.

**Recommendation — hold final sign-off.** Keep the accepted Phase 4 build intact. Three malformed inputs produced incorrect audio in memory. A rejected playlist edit also left the player ready to start the wrong recording. These are the first fixes I would authorize. No evidence here implicates the normal native or DoP packers. Avoid playing damaged or suspect files on this build.

The existing suite passed in debug and release. It proves exact results for specific fixtures. It cannot establish lossless handling of every supported file, uninterrupted physical output or an audible result. There was no physical playback, DAC acquisition, hardware measurement or system configuration change. USB acquisition is excluded from this review and all proposals.

| Priority | Decision | Evidence |
| --- | --- | --- |
| P0 | Block final acceptance on A1–A3 | Three reproduced cases of incorrect data reaching the software payload |
| P1 | Address A4–A5 and R1–R2 next. Investigate R3–R4 before changing them | Track boundaries, wrong selection after failure, delayed Stop and Quit, memory bounds and Core Audio teardown |
| P2 | Resolve A6, R5, I1 and the build checks in a separate pass | Small count discrepancy, error visibility, snapshot validation and reproducibility |
| Performance | Prioritize large artwork if this affects everyday use | Measured response time and memory grow with picture size. No audio hot-path rewrite warranted |

## Review basis

The approved feature commit is `0eefa74`. The acceptance record is `181bb7876f91561b6c50b491f233bfb5dbfe5576`, tree `3f151a2f72c6d825f93d5d5af92811cd57c11b91`. The primary checkout points to `b085f07`. Its files matched the tracked acceptance tree before review. The existing untracked engine audit draft and Finder metadata were left alone. Its provisional counts were not used. I reviewed the roadmap, status, architecture, testing, signal path, branding, supported formats, implementations and tests, then reran relevant draft probes and added independent measurements.

The build and all probes ran under `target/final-qa`, a fresh clone of the verified local bundle. No changes to product code, permanent tests, dependencies, app identity, live playlists or preferences. The accepted app, original Git bundle and baseline CLI remain in place. All locations below refer to the acceptance tree. Probes ran against production modules or isolated copies of their functions. They are separate from the committed test counts.

## P0 · Audio integrity

### A1 · Truncated SACD DST produces a full frame of invented samples

**Reproduced.** A stereo DSD64 decoder given just `fc 00` returned success and 75,264 one-bits, 37,632 per channel. A synthetic one-frame SACD image with audio sector prefix `25 90 02 00 00 00 04 fc 00` produced 4,704 payload words of `ffff` through Sequence and reached normal EOF. A short uncoded `00 12` received silence padding. The correct output length conceals the missing input. No malformed payload was sent to hardware.

**Cause and proposal.** In `src/reader/sacd/dst.rs:43–55,299–367,398–433`, exhausted input supplies zero bits even for structural fields. Uncoded copies supply missing bytes. Reject incomplete headers, tables and uncoded bodies. Establish valid arithmetic-decoder termination and test against independently decoded, known-good compressed frames before changing the bit reader.

**Regression risk — high.** A blanket EOF check could reject legitimate terminal lookahead. Tests at lines 453–460 and 492–502 explicitly expect zero extension or padding. Separate primitive behavior from complete-frame validity. Require exact channel matches on good material and an error before emission of each bad frame. Valid compressed DST remains the largest verification gap.

### A2 · DSF may read ID3 metadata as right-channel audio

**Reproduced.** Stereo MSB-first DSF, 16 samples per channel, four-byte planar blocks, four data bytes `12 34 ab cd`, then an ID3 header at file offset 96. Sequence returned left `1234` and right `4944` (the letters ID), then successful EOF. The right plane was missing. A separate truncated-file test in the suite passes because it lacks this adjacent tag.

**Cause and proposal.** `src/reader/dsf.rs:92–135,166–189` limits the average byte count but fills a block from the underlying file. Check physical length, metadata offset, declared data end and every required channel extent with checked arithmetic. Bound reads to audio and refuse incomplete planes.

**Regression risk — moderate.** Keep legitimate final padding, both bit orders, partial final bytes and seek-to-tail behavior. Test short files with and without a tag and distinguish unused padding from missing audio.

### A3 · FLAC metadata can silently change channels, precision, rate or length

**Reproduced.** In four separate copies of `tests/fixtures/stereo-ramp.flac`, change only the indicated field of the big-endian value at zero-based bytes 18–25. The frame remains unchanged.

| STREAMINFO mutation | Observed result |
| --- | --- |
| Channels minus one = 0 | 64 left codes returned from 64 stereo frames. Right channel omitted |
| Bits minus one = 7 | First two widened codes −26,214,400 and +32,768,000, outside signed 24-bit range |
| Rate = 96,000 Hz | The original 44,100 Hz frame was reported at 96,000 Hz |
| Total frames = 32 | All 64 frames returned before Sequence reported the length error on a subsequent read |

**Cause and proposal.** `src/reader/flac.rs:132–156,208–215,302–337` uses STREAMINFO to select planes and widen samples. `src/sequence.rs:253–263` checks length at EOF. Validate channel count against the decoded block before indexing, then duration, remaining length, precision, rate and sample range before appending. A larger declared channel count also risks a plane-index panic. Never clamp or rescale invalid data.

**Regression risk — moderate to high.** Claxon 0.4.3 exposes block channels and duration, but its returned Block lacks frame precision and rate. Establish a narrow means to verify those fields before selecting a fix. Preserve fixed-block short tails, CUE spans and signed extrema. A separate CRC-correct ramp using the frame's inherited precision code returned an explicit unsupported-header error and zero codes. Document that decoder limitation separately from silent corruption. No dependency change proposed without comparison tests.

## P1 · Track boundaries and reliability

### A4 · A data track changes the preceding CUE movement

**Reproduced.** At 96 kHz, use one file with AUDIO 01, MODE1/2352 02 and AUDIO 03 at cue ticks 0, 25 and 50. Movement 1 returned 32,000 frames starting at source frame 32,000, omitting the opening and including the interval identified as data. Its expected audio interval is [0, 32,000). `src/reader/cue.rs:278–304,326–365` skips the track declaration but applies its INDEX to the previous audio track. The test at 463–474 checks numbering and the next audio start, missing the overwritten start.

**Proposal and risk.** Keep non-audio indexes separate and end the previous audio at the correct boundary, or explicitly reject ambiguous mixed sheets. Compare actual codes on either side. Preserve INDEX 00/01 handling, multi-file sheets, track numbers and ordinary gapless CUE joins.

### A5 · SACD timecodes and FLAC seek points can disagree with the payload

**Reproduced on synthetic inputs.** Two distinct raw SACD frames stamped 0,0 passed the two-frame sample-count check. The 0,1 control and seeking to its second frame passed. With two frame starts in one sector and short synthetic DST bodies, linear reading returned both, but seeking to DoP frame 2,352 reported 4,704 and EOF. This establishes a search edge case on the fixture. Frequency on real discs is unknown. Separately, changing byte 53 of `stereo-ramp-seek.flac` from 64 to 63 preserved the offset. A seek to 75 reported 75 but returned frame 76, first left code 150,528 instead of 147,200, with only 20 frames left.

**Proposal and risk.** Check expected SACD timecodes and inspect the preceding candidate sector when a search could skip a second start. Validate seek points against frame identity or fall back to a known-good earlier position. See `src/reader/sacd/mod.rs:281–339,382–410` and `src/reader/flac.rs:170–187,217–244,341–355`. Preserve shared-sector tails, absolute disc start offsets and the existing short fixed-block FLAC regression. Blindly trusting the decoder's block time can reintroduce the earlier short-tail bug. Verify with a valid multi-start reference before changing search behavior.

### R1 · Rejected linked-queue edit can play the wrong track

**Reproduced with an injected helper error.** Start A in linked [A, B]. Remove A and make the second QUEUE request fail. The playlist became [B], the queue stayed [A, B] and the link remained active. Choosing B sent START for index zero. The helper's recorded starts were A, A. The error banner appeared, but the next action still used the stale mapping. This tests a rejection, not its frequency in normal operation.

**Cause and proposal.** `macos/Player.swift:416–426,498–504,546–569` saves the list before the queue acknowledgement. Play trusts the link and installation flag. Invalidate a failed link, reconcile the ordered occurrence IDs before START and save only a coherent pairing. Test rejected edits, persistence failures, relaunch, duplicate paths, deletion, reorder and successful retry. Preserve independent queues and the current occurrence where it survives. Avoid replaying an edit when the helper's acknowledgement is uncertain.

### R2 · A blocked media request delays Stop and Quit

**Reproduced in the real idle bridge.** After HELLO, ARTWORK on a disposable blocked pipe was followed by STOP and QUIT. No reply came during 1.505 seconds. Releasing the fixture produced ARTWORK, stopped STATUS and BYE in order. This models a stalled read. Finder rejects nonregular files, and no claim is made about typical disk latency or an active-device hang.

`macos/Backend.swift:65–135` serializes requests, waits for a newline and waits for process exit. `src/bridge.rs:222–265,545–570` handles file work inline. The worker's existing startup cancellation tests do not cover a command still behind a file read. A seek can also wait on the reader lock in `src/player.rs:602–610,1039–1066`. That second path is an inspection risk.

**Proposal and risk.** Reject unsupported file kinds consistently, discard obsolete queued artwork work and test bounded handling of delayed replies and stalled seeks. Keep one request per reply, preserve cleanup and surface an uncertain shutdown. Abandoning a read without consuming its reply can misroute subsequent status. Do not force-terminate the helper as a routine timeout strategy.

### R3 · Input-controlled memory sizes lack consistent limits

**Code inspection.** DSF block size feeds scratch and per-channel allocations after positive/even checks. DSDIFF PROP and DIIN lengths reach a vector allocation before a body read. A zero packet count in a DST frame decreases below zero and can accumulate continuation data. See `src/reader/dsf.rs:92–135`, `src/reader/mod.rs:145–148`, `src/reader/dff.rs:48–54,133–165` and `src/reader/sacd/mod.rs:221–255`. No exhausting allocation was attempted.

**Proposal and risk.** Validate lengths against the enclosing file, checked channel products and supported format bounds before allocation. Reject impossible packet counts. Test with short synthetic files that declare large sizes, including valid multichannel and large-tag controls. Arbitrary low caps could exclude good albums.

### R4 · Core Audio teardown failures can escape the inspector

**Code inspection only.** `src/output/stream.rs:448–452,519–551,573–613` logs a failed stop, ignores callback destruction status and frees the context. Some restore failures are logged only. `src/player.rs:634–641` returns the reader result. Swift can therefore display “Stream closed · no release error reported” without receiving a known Core Audio failure. A callback lifetime risk exists if teardown fails while calls remain possible. No late callback, device failure or crash was reproduced.

**Proposal and risk.** Simulate stop, destroy and restore failures before deciding how to propagate errors and establish callback quiescence. Surface confirmed failures without inferring physical handback. Preserve orderly shutdown, original errors and single cleanup. This is Core Audio only. No USB acquisition change.

## P2 · Accuracy and maintainability

| ID | Finding and evidence | Proposed improvement and regression risk |
| --- | --- | --- |
| A6 | **Reproduced.** A stereo 17-bit-per-channel DSF reported one DoP frame via `Source::total_frames`, two in the segment and two on read. `src/reader/mod.rs:172–190` floors the byte division. `src/sequence.rs:52–74` rounds up. The start offset clamp in `src/player.rs:413–420` can exclude the final partial frame. A stereo DFF with five payload bytes silently returned the first four and EOF (`src/reader/dff.rs:90–106,238–250`). | Keep exact sample duration distinct from padded carrier capacity. Test lengths around 8, 16 and 32 bits and the last resumable frame. Reject incomplete DFF channel groups without counting an external chunk pad as audio. Preserve unpadded compatible joins. |
| R5 | **Reproduced.** IMPORT_DETAIL accepted a seven-byte `.dsf` containing “not audio” as a title with empty media fields. DETAILS returned an unrecognized-container error. `src/bridge.rs:202–232` discards the first open error. Swift tests use empty files as import stand-ins. | Separate absent tags from unreadable audio. Preserve successfully imported items, report the affected file and reason, and replace empty positive fixtures with small valid inputs before tightening behavior. Avoid changing playlist IDs or scanning folders automatically. |
| I1 | **Injected reply.** Swift accepted state `unknown`, index 77, NaN elapsed, duration −2 and rate −1 as active. `macos/Player.swift:11–24,746–777` parses numbers but checks neither domains nor allowed states. `macos/SignalPath.swift:13–23,64–79` checks the detail identity but accepts duplicate keys and assumes native exclusivity from the carrier. No such reply was seen from the shipped worker. | Validate the base status before publishing it. Treat inconsistent optional detail as unavailable. Test bad indexes, nonfinite times, state, encoding, missing fields and duplicate keys. Preserve the 12-field reply, idle zero values, stopped error and bookmark behavior. |
| B1 | **Observed.** Strict Clippy fails on one DST table loop. The local documented exception passes. The CI workflow uses strict Clippy, tests Rust only and directly tracks pushes to dev. The lockfile is present, but CI follows moving stable/macOS versions. The manifest declares Rust 1.85. Only 1.100.1 was installed. Chained let conditions such as `src/engine.rs:305–306` warrant a minimum-version check. | Verify the claimed minimum on a clean runner, align the documented and CI commands, and cover the Swift and package scripts. Keep a strict lane. Any loop cleanup should preserve all table entries and be reviewed separately from decoder behavior. No toolchain or lint policy changes made. |

**Code structure.** The shared worker, source-sample timeline, pure packing functions and occurrence IDs are worth retaining. The highest maintenance costs are duplicated units and positional protocol fields. Rust constructs 12 status and 19 detailed import fields while Swift indexes them manually. Add cross-language fixture assertions before changing either layout. Core Audio and native feeder loops share seek and EOF assumptions. Exercise the same cancellation and boundary cases on both and retain their different output semantics. No case for a general abstraction rewrite.

## Positive evidence and coverage limits

| Path | Verification on this revision | Remaining gap |
| --- | --- | --- |
| Native DSD and DoP | Existing tests compare both channels from poisoned DSF tails, both stored bit orders, reader-block seams and unaligned joins. They check earliest-byte-first native packing, DoP marker phase across callbacks, extra-channel silence, pause and underrun behavior. | Actual device delivery, long-run timing, multichannel source mapping and DSD512 hardware were not measured. |
| Mixed DSF and raw DSDIFF | An extra run alternated 1,025 pairs of stereo DSD64 tracks. DSF held 13 bits per channel, LSB-first bytes `8b 19 / c2 0a`. DFF held interleaved MSB-first `42 96 68 9c`. Both packing widths matched 29,725 chronological bits per channel, 2,049 joins and terminal 0x69-pattern padding. | The long comparison checks payload before DoP markers. The separate callback test checks 05/FA alternation. No DAC was involved. |
| SACD | Two synthetic raw stereo DSD64 frames spanning ten sectors matched all 9,408 interleaved 16-bit payload words. Seeking to frame two reproduced the exact suffix. The suite also exercises TOC, demux, uncoded DST and decoder primitives. | No trusted full compressed DST comparison. Add known-good disc boundaries, seeks and truncations before accepting A1 or A5. |
| FLAC and PCM | Existing 16-bit stereo ramp, 75-of-96 short-tail seek, adjacent CUE spans and following track passed. An independent verbatim FLAC writer generated 96,017 stereo frames at 96 kHz, 24-bit, blocks of 4,096 with a short tail. All 192,034 sample codes matched. Two copies through the production in-memory fill function matched 192,034 stereo frames per layout, with a silent third output, 511-frame calls and zero underruns. Layouts were packed 24-bit LE and BE, low and high aligned 24-in-32 LE, and float32 LE. | These checks use generated codes. Local afconvert could not supply a separate decode comparison. Add independent predictive, mid/side and multichannel fixtures. Real Core Audio negotiation and FLAC output remain untested. |
| Controls and errors | Rust covers duplicate occurrences, prefetched-edit invalidation, repeat, seek after read-ahead, missing and incompatible successors, startup cancellation, failure cleanup and helper death. Swift fixtures cover linked and independent edits, paused seek, explicit resume, failure bookmarks, retry, stale errors and Stop during startup. | Add R1 and R2, a forced join between poll and media action, paused edits and late replies during Quit. Test failures after a valid prefix without appending invalid bytes. |

The PCM reference at zero-based frame i was L = (13,007 × i mod 2²⁴) − 2²³ and R = 2²³ − 1 − (7,951 × i mod 2²⁴). The extra callback harness compiled the unchanged `IoContext::fill` body and encoding code with a memory ring. It never registered a device callback. For the DSD comparison, reverse the DSF bytes, take exactly 13 bits per channel, append that channel's two DFF bytes and repeat. Compare unwrapped payload per channel, including only terminal padding.

## Application and macOS integration

- **Startup and Quit.** Three additional cycles of the production Player and signed helper, with a disposable FLAC entry, restored the same UUID, queue, selection, Repeat Track and 0.25-second bookmark. STATUS_DETAIL stayed stopped. Shutdown returned no error and the saved values survived rereading. The scripted cold-launch test observed only HELLO and OUTPUTS before input. The standalone helper returned READY, OUTPUTS, stopped STATUS_DETAIL and BYE. Zero outputs were visible to this execution session.
- **Interactive launch remains unverified.** A disposable test bundle with its own ID, store and automatic Quit instrumentation aborted in macOS `_RegisterApplication` during `NSApplication` initialization, before the player delegate or helper ran. The session probe returned no graphical session. This result neither verifies nor diagnoses the accepted GUI. The live app was not launched. Repeat Finder launch, window restore, About, Dock menu and Quit in a logged-in desktop session using an isolated profile.
- **Inspector.** `src/bridge.rs:409–482` builds both sections from a single status snapshot. `macos/Player.swift:725–742` discards superseded polls. The existing 250 ms poll switches commands only while expanded. The simulated join, mode, device, source and clearing tests passed. Selected output is distinct from the worker's active device. Queue depth includes native transfers in flight. The displayed processing description and zero underruns cannot prove payload identity, DAC lock or driver handback. See I1 and R4.
- **System actions.** Finder delivery before startup and during imports, rejection of directories, stale and idle action guards, paused seek, sleep activity lifetime and sleep Stop passed at model level. Reviewed `macos/App.swift` and `macos/SystemPlayback.swift` for menu routing, keyboard focus, Now Playing, artwork reuse, wake and termination. Media handlers return success before main-actor dispatch can reject a busy or stale request. Verify actual media-key routing, Dock actions, rapid artwork changes and sleep/wake with other apps present. No physical RU7 result is inferred from prior acceptance.
- **Packaging.** The separate copy passed strict ad hoc signature, property list, resource, system-only linkage and idle worker checks. The rebuilt plist, license, icon and About PNG matched source bytes. The existing approved bundle also passed strict signature verification. Bundle ID remains `local.dsd-rust.player`, handler rank Alternate, minimum macOS 13.0. Mach-O minimums were 13.0 for Swift and 11.0 for the helper. Only arm64 macOS 27.3 was tested. This verifies local packaging, with no distribution or notarization claim.

## Performance and efficiency

Measurements are local snapshots on arm64 macOS 27.3 (26C62), using cached synthetic files. CPU is user plus system time from child process accounting. RSS is peak resident memory per process. No whole-app playback, physical I/O scheduling, long-run leak test or battery measurement was possible.

| Workload | CPU time, median of three processes | Peak RSS range |
| --- | ---: | ---: |
| Signed helper, 5 s idle including launch and Quit | 9.2 ms | 11.5–11.6 MiB |
| Signed helper, 20 stopped STATUS_DETAIL queries at 250 ms intervals | 10.2 ms | 11.5–11.7 MiB |
| Signed helper, 1,000 sequential DETAILS queries on the tiny FLAC | 43.8 ms | 11.7–11.9 MiB |
| Stereo DSD256 DSF, native 32-bit packing, 200 s of input | 353 ms | 4.36–4.41 MiB |
| Stereo DSD64 DSF, DoP payload preparation, 200 s of input | 95.8 ms | 4.38–4.41 MiB |
| Stereo 24-bit 96 kHz verbatim FLAC, 19,203,400 frames | 414 ms | 4.47–4.56 MiB |

The last three rows use an optimized offline reader, Sequence and packing harness with reused output buffers and no real-time waits. The DSF runs each process a ten-second LSB-first file twenty times. FLAC runs the reference file 200 times. These are throughput samples, not playback CPU percentages. Per-block slice vectors in `src/reader/mod.rs:193–203`, FLAC plane vectors and the pending-to-output copy in `src/reader/flac.rs:132–156,208–215` are real. Their measured aggregate cost gives no reason to complicate packing or buffering now. Profile genuine compressed DST separately.

### Artwork and metadata

Seven loads per size, same 1024-pixel PNG with inert ancillary padding to vary transfer size, embedded as a FLAC front cover. Times are medians. Swift measurements include the helper round trip, conversion and 512-pixel thumbnail, excluding the intentional 120 ms view delay. The helper-only measurements came from separate processes. Do not subtract them to estimate decoder time.

| Image bytes | Helper ARTWORK reply time | Helper peak RSS | Swift load | One DETAILS batch of 105 references |
| --- | ---: | ---: | ---: | ---: |
| None | 0.015 ms | 5.1 MiB | 0.18 ms | 3.5 ms |
| 91,693 | 0.97 ms | 6.0 MiB | 8.8 ms | 4.0 ms |
| 1 MiB | 11.0 ms | 19.2 MiB | 56.7 ms | 9.9 ms |
| 4 MiB | 45.4 ms | 61.3 MiB | 216.4 ms | 29.4 ms |

The 4 MiB image became an 8,388,638-byte reply including framing. Rust hex-encodes each byte, then the bridge escapes fields. Swift builds strings, decodes the hex and downsamples off the main thread. The view retains its own thumbnail and Now Playing reuses it. There is no shared cache across occurrences. See `src/bridge.rs:250–265`, `macos/Backend.swift:96–114` and `macos/Artwork.swift:14–33,90–116`.

**Recommended only after correctness work.** First measure a small bounded thumbnail cache for repeated source images and avoid redundant processing of known hex fields. Invalidate on source, sidecar or metadata changes. A cache keyed solely by album title risks displaying the wrong cover. FLAC metadata reads through skipped picture bodies in `src/reader/flac.rs:264–276`. Benchmark a length-checked seek over those bodies with truncated and valid controls. Preserve the current protocol and off-thread thumbnail work.

**Playlist persistence.** Seven optimized atomic saves each, synthetic short titles and a full linked queue, took median 1.05 ms at 105 entries, 4.02 ms at 1,000 and 34.08 ms at 10,000. `macos/Player.swift:404–425,725–738` saves the full snapshot on the main actor, including periodic progress. Leave the current design for ordinary album-sized lists. Only revisit if large-list stalls matter. Any future coalescing must preserve the final Quit bookmark, write order and atomic replacement.

## Reproduction and build record

Run from a new clone of `local-checkpoints/macos-gui.bundle` on branch `macos-gui` at `181bb78`. These commands reproduce the existing checks. The synthetic probes described above were temporary and have not been added to the regression suite. Keep malformed fixtures off every audio device.

```sh
export CARGO_TARGET_DIR=target/gui-build CARGO_NET_OFFLINE=true
export DSD_PLAYER_LOG_DIR="$(mktemp -d)"
cargo fmt --all -- --check
cargo check --all-targets --locked --offline
cargo test --locked --offline
cargo test --locked --offline --release
cargo clippy --locked --offline --all-targets --all-features -- -D warnings
# Run this separately after the known strict lint failure.
cargo clippy --locked --offline --all-targets --all-features -- -D warnings -A clippy::needless_range_loop
./macos/build.sh
tests/check-playlists.sh
tests/check-standalone.sh
codesign --verify --deep --strict 'target/gui-build/Rust in Peace.app'
target/gui-build/release/dsd-rust --help
target/gui-build/release/dsd-rust info tests/fixtures/stereo-ramp.flac
```

| Check | Result |
| --- | --- |
| Rust debug and optimized | Each passed 177 unit + 4 integration, zero failed or ignored. Same 181 tests in both profiles |
| Formatting, all-target check and documented Clippy command | Passed |
| Strict Clippy | Failed only on `clippy::needless_range_loop` at `src/reader/sacd/dst.rs:379–388`. No suppression added |
| Release build, Swift suite, standalone copy, strict signature and CLI smoke | Passed. CLI identified 64 stereo frames at 44,100 Hz and 16 bits |
| Live desktop and physical output | Open as described above. See [manual acceptance checks](TESTING.md#phase-4-acceptance) |

Rust 1.100.1, Swift 6.4.4 in Swift 5 mode, Xcode 27.3 (27C47), SDK 27.3. Offline resolution succeeded with the local cache. Cargo metadata listed 104 packages including the root for arm64 macOS. The lockfile pins Claxon 0.4.3, rtrb 0.4.0, coreaudio-sys 0.2.18 and bindgen 0.72.1. Rust uses LTO and one codegen unit. Swift uses the host architecture and optimization. SDK-based bindings, toolchains, build paths and local signing are additional inputs. The rebuild passed functional checks but differed in binary hashes. Byte-for-byte reproducibility is unproven.

| Preserved input or comparison | SHA-256 |
| --- | --- |
| Original CLI at `target/release/dsd-rust` | `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d` |
| Original Phase 4 bundle archive | `e8c42b64379666e2a2cd14d921ae682ab8c0774451c23cb4ac8f4cabc2872eea` |
| Approved app helper | `5ea4864271d54122ddd68677a8da57acf4356d29ad90070bf30196eb029a0a1e` |
| Approved app frontend | `cf85614840175c1f0c9bdfe0ba96dacde0041ea822bf191b07c6872e60c57fe2` |
| Isolated rebuilt helper | `06758053d55cd7947305a519d3d779409993aea9fc7dfc37633d2a8474be7734` |
| Isolated rebuilt frontend | `20277932b0d3fea96f0c7b046036ec2f685ccccc2803b284791f60093f25b482` |
| Cargo.lock | `52cc30ec6b3b24434793e374c0f1f64e718e6f60c684e6547cdfa897718bd929` |

## Remediation plan at review time

1. **First pass — A1–A3 and R1.** Add failing regressions before each narrow fix. Require zero invalid samples from the affected block, exact valid payloads and the requested occurrence after a rejected edit. Gate DST changes on a trusted compressed reference.
2. **Second pass — A4–A5 and R2–R4.** Correct movement and seek boundaries. Reproduce remaining lifecycle risks with test doubles before altering cleanup. Keep device acquisition unchanged.
3. **Separate follow-up — A6, R5, I1 and B1.** Align counts, error handling, snapshot validation and build checks. Trial artwork improvements only if their measured cost warrants the regression risk.

Rerun both Rust profiles, Swift, packaging and the deterministic comparisons after any approved work. Record desktop verification and physical listening separately by recording format, DAC and transport. This review authorizes no implementation or publication.

## First-pass verification

The owner approved A1–A3 and R1 after the review checkpoint \`ca85990\`. The changes are confined to the three readers, queue synchronization, tests and documentation. The Phase 4 build remains available unchanged. Findings A4–A6, R2–R5, I1, B1 and the proposed performance work remain open.

| Finding | Regression evidence and outcome |
| --- | --- |
| A1 · DST | The original decoder accepted a two-byte compressed header and a short uncoded body. The revised reader requires real header and seed bits, complete uncoded planes and at most one 12-bit code word of terminal lookahead. The synthetic SACD image now fails at track 1, frame 0 with zero payload words. A packet shortened by one byte also fails the sequence test. |
| A2 · DSF | The original ID3 fixture now reports incomplete audio and returns zero codes. The first valid block of a later-truncated file survives. Each block is constrained by the data chunk, nonzero file size and tag offsets, and physical EOF. Both bit orders and the valid 77-sample tail pass. |
| A3 · FLAC | The four original metadata mutations now return zero codes with specific errors. The reader checks decoded channels, block size, remaining samples, precision, rate and reconstructed values before widening. Tests cover a larger channel declaration, an invalid second block after 64 good frames and a CRC-valid out-of-range right channel. |
| R1 · Queue | Before the change, a rejected deletion led directly to another START at the old index. Now the saved edit detaches the last acknowledged queue and retains its bookmark. A further rejection sends no START. An explicit successful retry sends a complete queue and starts the requested occurrence. Failed writes leave memory and helper unchanged. Reversed duplicate occurrences on relaunch invalidate the link. |

### Evidence and limits

- Both independently encoded stereo DSD64 frames matched the original signals in an offline FFmpeg comparison. Rust recovered all 150,528 channel bits exactly. The [fixture notes](TESTING.md#phase-5-first-pass-regressions) describe the independent signals and tests. The lookahead bound detects exhaustion beyond a code word. It cannot detect every possible damaged or shortened bitstream. Real-world compressed album coverage remains limited.
- Both DSD payload widths matched their reference on 2,049 mixed DSF/DSDIFF joins each. The raw SACD control and its seek matched. Stereo 96 kHz, 24-bit FLAC matched all 192,034 source codes. All five PCM layouts reproduced 192,034 frames each across a repeated track. The separate A6 count discrepancy still reproduces.
- Across six runs per binary in alternating order, median CPU time for 19,203,400 cached FLAC frames increased from 0.409 to 0.420 seconds, about 2.7%. Median peak RSS was 4.48 and 4.46 MiB respectively. This measures the offline decoder and sequence harness. Live playback overhead remains unmeasured.
- Debug and release each passed 186 unit and four bridge tests with zero failures or ignored tests. Formatting, all-target checking, documented Clippy, release build, Swift tests, strict signature verification, standalone packaging and the CLI smoke check passed. Strict Clippy still reports the inherited \`needless_range_loop\` in the DST tap table. No lint suppression was added.
- Three idle Player and signed-helper cycles retained the disposable playlist, occurrence, repeat mode and bookmark through shutdown. No GUI window, physical DAC or audible output was tested. The tests used no USB acquisition. No live playlist, preference, approved app, baseline CLI, dependency or system configuration changed.

The candidate app is isolated in \`target/final-qa/target/gui-build/Rust in Peace.app\` relative to the primary checkout. The documentation checkpoint and the accepted Phase 4 bundle remain separate. No publication was performed.
