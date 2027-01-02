# Development status

## 0.1.9 build 26 · January 2, 2027

The [release notes](releases/0.1.9.md) cover the DSD mode selector, one-second interval after releasing an incompatible output, native USB checks, queue edits, album covers and playlist scrolling. Compatible queued tracks continue on the same stream.

Debug and release each passed 291 unit and 5 integration tests. Formatting, strict Clippy, the macOS build, Swift playlist and table checks, standalone checks and ad hoc signature verification passed. The verified disk image contains the tested application. See [testing](TESTING.md#build-26-hardening) for the distinction between host-side checks and independent hardware validation.

The listener reported no audible issues when changing playback formats on the iBasso DC-Elite after the one-second interval was added. The exact sequence of rates and transports was not recorded for this test. The result supports keeping the interval. It does not isolate the cause or establish a minimum delay for other devices.

## Release 0.1.8 · December 30, 2026 · build 17

The owner approved the build 17 source on `main` and the arm64 installer for the latest GitHub release. The [README](../README.md) and [0.1.8 notes](releases/0.1.8.md) cover nested imports, album navigation and shared credits, direct DSF replacement, backup requirements and local SACD corrections. The application and installer are unchanged from build 17.

Rechecked 267 unit tests and 5 integration tests in each Rust profile, formatting, documented Clippy, Swift playlist and metadata checks, standalone lifecycle and strict signing with the staged app. The arm64 disk image passed verification and matched the recorded SHA-256. Checked the documentation links, shell syntax and version against the app. The baseline CLI is unchanged. No new physical playback tests. The manual external-drive and SACD checks in [Testing](TESTING.md#metadata-editing) remain separate from these results.

## Recursive folder import · December 30, 2026 · 0.1.8 build 17 local candidate

Dropping a folder or choosing Add folder now walks all nested directories once per selection. The playlist shows an import indicator. The importer skips dot-prefixed entries and avoids directory symlink loops. It sorts paths within each selected root, keeps the existing album and disc ordering, and suppresses repeated paths and logical tracks from overlapping inputs. Separate imports still allow deliberate duplicates. No library monitoring, automatic startup scan, playback or DAC changes. A failed or empty selection leaves the existing playlist intact.

Debug and release each passed 267 Rust unit and 5 integration tests including shared format, payload and DoP marker checks. Formatting, documented Clippy, Swift, standalone lifecycle and strict signing passed. A simulated Finder drop exercised a parent folder without music at the top level, overlapping selections, Unicode paths, a damaged image and an empty folder. A separate run with the packaged helper imported all 201 synthetic stereo DSD128 DSFs once through 40 levels of nesting and stayed stopped. No physical DAC tests or personal recordings were used.

The build 17 arm64 DMG passed checksum, decompression comparison, extracted file comparison, Applications link, strict signing and idle helper checks. SHA-256 `ac2b028b991b2a771296e00e2854b5072913709b28cc541e61be72b86ad182d2`. Baseline CLI unchanged. No installation or GitHub publication.

## Album editor navigation and artist cache · December 30, 2026 · 0.1.8 build 16 local candidate

Previous and Next follow editable track occurrences in the current album section. The counter uses playlist order. The controls disable at the boundaries, including both on a single track. Moving with edits offers Save and move, Discard and move, or Keep editing. The editor rechecks boundaries after saving in case a changed grouping field split the album. Navigation is independent of the selected playlist row, playback and the broader artist batch feature.

Older saved DSF rows may have only the first artist. A previous single-track save refreshed one entry while its siblings kept the older credit. Visible legacy entries now request a passive artist refresh when idle. Matching playlist and queue copies get the full display credit. Offline entries remain eligible for a later read. No source files are written by this migration.

Both Rust profiles passed 265 unit and 5 integration tests, including the shared format and payload suites. Formatting, documented Clippy, Swift, standalone and strict signing checks passed. Offscreen clicks on a disposable three-track album followed by a different album confirmed disabled endpoints, forward and reverse navigation, unchanged selection and idle transport. Swift checks include singleton, split and merged sections, SACD positions, queue copies, restored credits and unchanged DSF bytes. The original album and playlist were inspected read-only. No physical playback or listener file edits. Manually check the unsaved draft choices on disposable tracks.

The build 16 arm64 DMG passed checksum, raw image comparison, extracted file comparison, Applications link, strict signing and idle helper checks. SHA-256 `c6a0d41534d9fd80d1bbb158784ac1b13893ef7753347bae93c2e5319bbce9e4`. The installed application and baseline CLI are unchanged. No publication.

## DSF artist consistency · December 30, 2026 · 0.1.8 build 15 local candidate

Artist and Album artist support editable name lists. Copy from Artist transfers the full list. Matching duplicate frames appear once. Conflicting sources are identified separately so the listener can choose a value or edit the list. Saving an edited credit updates and verifies every matching frame, including custom descriptors. Other multi-value fields remain locked.

Artist-only batch edits can cross inconsistent album-artist headings within the current playlist, matching a nonempty album title and album folder. The count and warning appear before saving. Already matching credits are refreshed without replacing those files. Other batch edits keep the ordinary album group boundary. Playlist order, image overrides and playback addresses are unchanged. The display reader now includes all names within a multi-value artist frame. Old cached titles and credits can be refreshed with Refresh playlist metadata.

Formatting and documented Clippy passed. Debug and release each passed 265 unit and 5 integration tests, including shared format, channel payload and DoP marker checks. Swift tests passed with five synthetic DSFs split by inconsistent credits, a conflicting duplicate, excluded folders and titles, plus byte comparisons. Synthetic clicks on the isolated editor verified Copy from Artist and five-file selection. The original album was inspected read-only. No listener files were edited, and no DAC was used. Check external-drive saves on copies before release.

Standalone and strict signing checks passed. The build 15 arm64 DMG passed checksum verification, decompression comparison, extracted payload comparison, Applications link, signature and idle helper checks. SHA-256 `ebb57fe59ad27df9ad52f01af43aa726c3fa07e5e0432548525f99a554cc92fd`. Baseline CLI unchanged. No installation or publication.

## Metadata editing · December 30, 2026 · 0.1.8 build 14 local candidate

The pencil beside Recording details opens a scrollable dark editor while playback is stopped. It offers classical credits, work and movement, publication fields, existing custom text, and direct DSF front cover replacement or removal. File information and unsupported frames are read-only. Shared fields can be applied to the distinct files or image tracks in the current album group. Changing the album or album artist on just one DSF can change its grouping.

DSF saves require confirmation and space for a temporary copy on the source volume. The writer validates boundaries, preserves untouched frames, verifies the generated tag and compares every audio byte before replacing the original. It accepts tagless files and plain ID3v2.3 or v2.4 tags up to 8 MiB. Flagged, malformed and linked files are rejected. Repeated or multi-value fields are locked. There is no retained backup or album-wide rollback. SACD edits are stored in the playlist JSON by path and source track, survive refresh and reimport, and can be reset from the mounted image. Moving the image changes that identity. FLAC, CUE and DFF remain read-only.

Formatting and documented Clippy passed. Debug and release each passed 264 unit and 5 integration tests, including FLAC, CUE, DFF, PCM, payload and DoP marker checks. Swift checks with the bundled helper passed, including a two-file DSF edit, queue and playlist copies, artwork, stale saves and local ISO changes using a synthetic playlist entry. A separate comparison verified the header, exact frames and unchanged 8 MiB data payload of a synthetic stereo DSD256 DSF. Rendered the editor in an isolated offscreen window. Standalone and strict codesign checks passed. Baseline CLI checksum unchanged.

No personal music, DAC playback, installed app, installer or GitHub changes. Test with disposable copies on the external drive and a real SACD image before release. See [metadata checks](TESTING.md#metadata-editing).

## Development credits · December 29, 2026

The [README](../README.md#development) describes Charley023’s role in design, hardware testing and release decisions, and Codex’s role in engineering and documentation. [Commit attribution](../AGENTS.md#commit-attribution) records the convention for future joint work. The original upstream credits, MIT license and published history remain intact. GitHub controls how co-authors appear in its contributor lists.

Formatting, documented Clippy, 259 unit and 5 integration tests in each Rust profile, and Swift checks with the build 13 helper passed. No playback, application or installer changes.

## README refresh · December 29, 2026

The [README](../README.md) now leads with DSF and SACD album playback, explains DoP selection and experimental USB access, and summarizes the 0.1.7 buffering, diagnostics and DST changes. The DAC table describes stereo DSF listening examples across development builds. It makes no new hardware claims for build 13.

Checked the download filename, checksum, version, minimum macOS version, local links, section anchors and shell examples. The release DMG passed verification. Formatting, documented Clippy, 259 unit and 5 integration tests per Rust profile, and Swift checks against the installed build 13 helper passed. Documentation only. No new application build, hardware playback or release asset changes.

## Repository rename · December 29, 2026

[Charley023/rust-in-peace](https://github.com/Charley023/rust-in-peace) now opens on `main`, the former `macos-gui` branch. The branch pointed to the published 0.1.7 commit at the time of the rename. The original `dev` branch, release tags, upstream credits, MIT license and `dsd-rust` executable remain unchanged. Older notes use the branch name that applied at the time.

The README now uses the new download and clone URLs. Existing clones tracking `macos-gui` need to fetch and track `origin/main`. Preserve local work and check for divergent history before merging. This documentation update changes no application code or release assets.

## Release 0.1.7 · December 29, 2026 · build 13

**Physical acceptance.** The owner reported a passing physical test and approved build 13 for GitHub. The report did not specify the recording format, DAC, transport or individual scenarios. Earlier test entries describe their respective builds. See the [release notes and installer checksum](releases/0.1.7.md).

**Packaging.** The approved DMG passed verification again. The installed copy passed normal signature verification and matched the staged files byte for byte. Strict verification of the installed copy flagged Finder metadata on the helper, while the staged app passed strict verification. The approved disk image is unchanged.

### Build 13 software checks

**Native DSD help.** The Experimental caption and circled exclamation mark open the approved SwiftUI popover about Core Audio, DoP, direct USB access through dsd-rust, bit preservation and compatibility risks. The title and switch still change the preference only when idle and ready. Help is independent of that setting. No changes to the worker, transport selection, device acquisition or stored preferences.

**Verification.** Synthetic clicks on the isolated SwiftUI control in an offscreen AppKit window opened the popover from the icon while locked and the caption while idle, with zero binding writes in each case. The title changed the binding once when idle and never while locked. Checked the rendered caption and complete popover. Debug and release each passed 259 Rust unit and 5 integration tests. Formatting, documented Clippy, Swift checks, standalone lifecycle and strict signing passed. The automated checks used no DAC. See [manual checks](TESTING.md#native-dsd-preference) for full-window interaction during playback and pause.

The build 13 arm64 DMG passed checksum verification, decompression comparison and app payload checks. SHA-256 `2cd1f09b2e05cd8a83f247f61daa1b628ac825424e00c624df87eefdd96315d5`. The build 12 image and baseline CLI hashes are unchanged.

## 0.1.7 build 12 · December 29, 2026 · local candidate

**SACD DST.** Replaced the final 12-bit cutoff with a check for premature exhaustion before the last 64 residual decisions across all channels. Retained structural checks, required a complete arithmetic seed and rejected a seed outside the starting interval. No changes to USB, transport selection, the build 11 read buffer, playlists or the interface.

**Evidence.** A temporary offline probe on Arion found that the old check would reject 78,712 of 873,600 frames of the Czech Music ISO. Valid endings needed up to 29 bits of lookahead and up to 63 decisions after exceeding the 12-bit allowance. The three-byte cut of the first predictor fixture needed 1,548 further decisions. The new synthetic frame needs 61 when whole and 114 after a one-byte cut. The 64-decision policy separates these cases. It is an empirical bound, with possible false positives on other encodings and false negatives on damaged packets. No checksum is inferred.

**Full comparison.** A second pass with the ordinary SACD reader compared each track with its adjacent DSF in per-channel MSB-first order, including disc frames 153 and 67,635. All 21 stereo DSD64 tracks matched in format, sample count, payload and end of stream. Zero mismatches across 65,750,630,400 DSD bits. The DSFs' independent provenance is unknown. No recording is included in the tests. The [DC-Elite DoP check](TESTING.md) remains open. No audio went to a DAC.

**Verification.** Debug and release each passed 259 unit and 5 integration tests, including truncated packets, synthetic DST output, seek and gapless joins, DoP markers and the shared format suites. Formatting, documented Clippy, Swift checks, standalone lifecycle and strict signing checks passed. The arm64 DMG passed checksum verification, decompression comparison and app file byte checks. SHA-256 `cb57b4fb6238d4c0dc7b676be653f7db744da567d2cc6d236085e050dd4f9a1b`. The build 11 image and baseline CLI hashes were unchanged. No installation or publication.

## SACD ISO playback investigation · December 29, 2026

**Confirmed false rejection in the DST decoder.** On December 28 at 21:32 JST four local reports for the same 21-track Czech Music image recorded stereo SACD DSD64, integer DoP at 176,400 Hz on Primary Play Interface (DC-Elite), and zero underrun frames. Track 1 failed once at disc frame 153. Track 2 failed three times at 67,635. The ordinary reader at build 11 commit `01cc2e1` reproduced both errors offline after 3 and 27 successful frames respectively. The native reader capacity change does not address this path.

**Evidence.** Commit `9e1dcb6` added a final check in `src/reader/sacd/dst.rs` that rejects a decoded frame if arithmetic lookahead exceeds 12 bits beyond the packet. In a temporary copy, instrumentation recorded this position and compared the decoder's scratch planes with the adjacent DSF tracks before discarding a rejected frame. The two logged frames needed 17 and 14 bits respectively. Both matched in both channels. No rejected data was played or saved.

All 21 track lengths agreed. The first 750 frames (10 seconds) of each track yielded 15,750 frames with zero differing bits across both channels. The check rejected 1,421 of those frames, with lookahead from 13 to 23 bits. This sample demonstrates a false positive on every track. It does not establish integrity for the unsampled remainder or the provenance of the DSFs.

**Regression risk and next step.** Removing three final bytes from the synthetic `stereo-predictor.dst` fixture produced 21 bits of lookahead and 300 incorrect DSD bits. A 23-bit threshold would accept that damaged payload. Test a termination check against independently generated valid long-lookahead packets and damaged controls. Preserve header, seed, sector and packet checks, fail closed on known corruption and verify the complete album against the DSFs before shipping. Do not substitute silence, skip failed frames or relax the limit based on the observed maximum alone.

**Checks.** The 19 existing SACD tests passed. An initial suite run reused a temporary test binary without its input variable. After confirming source equality and forcing recompilation, the locked offline release suite passed all 257 unit and 5 integration tests. No application, media, playlist or output changes. No hardware playback test.

## 0.1.7 build 11 · December 29, 2026 · local candidate

**Change.** Native DSD defaults to 1,500 ms of reader capacity on every DAC. The initial and post-seek prefill targets stay at 264 ms. Explicit CLI and TUI buffer sizes retain their original minimums and proportional thresholds. Stereo DSD512 uses an additional 5.38 MiB of ring storage. Core Audio DoP and PCM retain their 500 ms defaults. USB acquisition, the 256 ms transfer window, packet preparation, audio data and playback controls are unchanged.

**Arion comparison.** The same stereo DSD512 DSF was read from the external drive at a native carrier rate of 705,600 Hz. A temporary harness used the native feeder, sought to 53.162 s and consumed two seconds before each pause. Each ring filled, then remained idle for 60 seconds. A simulated consumer resumed in 4 ms steps for four seconds. The first run selected 500 ms explicitly and the second used the new default. No DAC or audio output was involved.

| Reader capacity | Peak file read after resume | Minimum remaining frames | Missing frames |
| --- | ---: | ---: | ---: |
| 500 ms | 965.817 ms | 0 | 331,417 (469.695 ms) |
| 1,500 ms | 965.125 ms | 372,647 (528.128 ms) | 0 |

Both runs reached the same byte position. In 12 additional warm release trials per size with alternating order, median time to startup prefill was 2.53 ms versus 2.52 ms. Median seek through refill took 10.29 ms versus 10.05 ms. These reader measurements exclude device acquisition, the real USB flush, UI and audible latency. A longer stall or a partially filled ring can still exhaust the reserve. [Physical DAC checks](TESTING.md#native-dsd-pause-and-refill-diagnostics) remain open.

**Verification.** Debug and release each passed 257 Rust unit and 5 integration tests, including the new stall and ring wrap regression, existing format and gapless suites. Formatting, documented Clippy, Swift checks, standalone lifecycle and strict signature verification passed. The arm64 image passed checksum, decompression and bundle byte checks. SHA-256 `eabd66e6f668d0aceedaa90fe7dc72ddf1168a6d6c94f3a6b83ba1727e86965e`. The installed build 10, previous DMGs and baseline CLI were preserved. No publication.

## 0.1.7 build 10 · December 28, 2026 · local diagnostics candidate

**Incident.** At 21:04:29.823 JST the DC-Elite native DSD512 session on a stereo DSF reported 2,713 missing carrier frames at 55.162 seconds. The subsequent UI total was 332,951 frames, equivalent to 471.869 ms at 705,600 Hz. The earlier build saved only the initial snapshot. Its log cannot establish the exact pause duration or the cause. The separate build 8 USB scheduling investigation had zero reader underruns.

**Comparison without a DAC.** A temporary test drove two real native feeders with the same passage from Arion and a temporary internal SSD copy. Both started near 53.162 s, ran for two seconds, filled to 352,800 frames, paused consumption for 60 seconds and resumed for four seconds. A simulated consumer requested stereo frames every 4 ms at 705,600 Hz. No output hardware, Swift, USB transfers or audible playback were involved. Initial overlapping trial runs were excluded because the second copy accessed Arion during the first pause. The following measured runs were sequential. The cache option applied only to the test descriptors.

| Read policy | Arion peak source read | Internal peak source read | Arion missing frames | Internal missing frames |
| --- | ---: | ---: | ---: | ---: |
| Normal | 965.729 ms | 0.872 ms | 328,595 (465.696 ms) | 0 |
| F_NOCACHE requested | 964.466 ms | 0.815 ms | 331,417 (469.695 ms) | 0 |
| Normal with file timing | 965.061 ms | 0.961 ms | 331,417 (469.695 ms) | 0 |

The final run measured 965.031 ms inside an Arion file read versus 0.879 ms for the internal SSD. Arion's longest interval outside a source read was 2.736 ms. Both rings were full at resume. Only Arion reached zero. This reproduces the shortage within about 2.2 ms of the reported silence without using the DC-Elite. It strongly implicates a delayed external file read after idle. The timing includes any descheduling during the call and cannot isolate the SSD, enclosure, USB link or macOS. Temporary music copies and the test harness were removed.

**Decision.** Keep the 500 ms reader ring and the existing USB schedule for this measurement build. The findings support testing a 1.5 s reader buffer separately. For stereo native DSD512 this adds about 5.38 MiB per active stream. Check startup and seek prefill thresholds, responsiveness, memory, payload continuity and both DACs before adoption. Keep the change independent of DAC model. No power configuration, transport policy or acquisition changes.

**Diagnostics.** Build 10 records the pause and reader timing described in [Architecture](ARCHITECTURE.md) and appends final silence totals to the initial report. See [manual checks](TESTING.md#native-dsd-pause-and-refill-diagnostics). Physical playback on this build remains unverified.

**Verification.** Both locked offline profiles passed 256 unit and 5 integration tests each, including delayed reads, pause sampling, burst accounting, native queue occupancy and existing format suites. Formatting, Clippy with the documented exception, Swift checks, standalone idle lifecycle and strict signing passed. The separate arm64 DMG passed checksum, decompression and payload checks. SHA-256 `df48fd8570a2e4255f269da809ec67d130b36b8a17e7529e331c719b6feb3db2`. Installed build 9, its DMG, and the validated CLI remain unchanged. No publication.

## 0.1.7 build 9 · December 28, 2026 · local candidate

About displays the marketing version and build from the bundle. The **Allow Native DSD** switch beside Output marks direct USB playback as experimental. It defaults to on, including older stores. Changes are saved while idle without sending a playback command. Off keeps the DoP capability checks and rejects unsupported DSD before native acquisition. Both modes retain exclusive Core Audio, original PCM settings and the existing USB timing changes. The signal path still reports the actual transport.

The debug and release suites each passed 252 unit and 5 integration tests. Rust formatting, Clippy with the documented exception, Swift, standalone and strict signature checks passed. New cases cover older stores, preference persistence, a simulated DoP resume, active playback protection, same-device policy changes and rejection before native acquisition. Offscreen AppKit rendering verified About and the 760-point toolbar. The arm64 installer passed checksum, decompression and bundle byte checks. SHA-256 `6a41d6408b015816d602e1dc4225ceb2b57cd7959c1019bed03e183a1bdba041`.

The installed 0.1.7 build 8 was left untouched. [Physical checks](TESTING.md#native-dsd-preference) and publication remain open.

## 0.1.7 build 8 · December 28, 2026 · local candidate

**Observed on 0.1.6.** At 20:26:56 JST a stereo DSD512 DSF on the iBasso DC-Elite (native DSD, 705600 Hz carrier) stopped after a 129.664 ms callback gap. Output frame 1122434 expired. The bus sample immediately afterwards was 1122439. The helper recorded zero reader underruns and zero feedback rejections. Descriptor timestamps remained about 4 ms apart. Earlier asynchronous write calls took up to 58.819 ms of wall time. The final gap occurred between a successful write return and the next callback. These observations cannot separate thread descheduling from driver or event delivery delays.

**Decision.** Schedule 64 four-millisecond native transfers for all DACs. Keep user-initiated QoS on the dedicated USB thread. The trace cannot establish CPU starvation or justify a higher priority throughout playback. Keep writes on that thread to preserve ownership and ordering. No changes to acquisition, packet preparation, transport selection, DoP or PCM. Budget for 32 additional transfer buffers and descriptor lists per native stream. The minimum prefill becomes 264 ms and the closing wait becomes 278 ms. Pause, resume, seek and track changes may take up to 128 ms longer to hear.

**Software verification.** The new regression failed on the old schedule. The same modeled timeline at 352800 and 705600 Hz went from 4.993 ms late to 123.007 ms early with consecutive submissions, including catch-up. A further 128 ms delay still fails closed. A second test checks pause, resume, seek flushing and slot accounting. Both locked offline profiles passed 250 unit and 5 integration tests each. Formatting, documented Clippy, Swift checks, standalone lifecycle and strict signature verification passed. The arm64 image passed checksum verification and a byte-identical decompression round trip. The original CLI hash is unchanged.

**Handoff.** The [hardware checks](TESTING.md#native-startup-and-failure-reporting) remain open. Verify the controller accepts the deeper queue and evaluate control response on both DACs before publication. No DAC was acquired for testing. The installed app remains 0.1.6.

## Release 0.1.6 · December 24, 2026

[Release notes and installer checksum](releases/0.1.6.md) cover Apple silicon build 7. The compressed DMG passed verification and a lossless round trip. HFS+ extraction confirmed the Applications link, identical file contents and executable permissions. The extracted app passed strict signature verification and the helper started idle and quit cleanly. The original CLI hash is unchanged.

The playlist menu now offers **Reorder Playlists…** when two or more playlists exist. Drag rows or use Up and Down, then Save or Cancel. Saving uses the existing playlist order on disk and preserves selection, contents, queue and playback. No migration or audio changes are required.

The 0.1.6 release build passed formatting, documented Clippy, both Rust profiles (248 unit and 5 integration tests each), Swift checks, standalone checks and strict signature verification. Tests covered duplicate names, invalid orders, persistence, failed writes and a simulated active linked queue with no playback messages. In an isolated AppKit window, Up moved Chopin ahead of Bach in the draft. Only Save changed the stored order. Physical drag gestures and DAC playback remain manual checks. The published 0.1.5 installer is unchanged.

## Release 0.1.5 · December 24, 2026

[Release notes and installer checksum](releases/0.1.5.md) cover Apple silicon build 6. The compressed DMG passed verification and a lossless round trip. HFS+ extraction confirmed the Applications link, identical bundle contents and executable permissions. The extracted app passed strict signature verification and its helper started idle and quit cleanly. The baseline CLI hash is unchanged.

Albums open collapsed on each launch. Clicking an album title selects its whole section for the move arrows. The heading accepts the first press even when the window is inactive. Dragging still uses album boundaries and double-clicking still plays the album. Hidden selections and headings cannot trigger track removal. The queue, playlist file format and audio engine are unchanged.

The 0.1.5 release build passed both locked offline Rust profiles (248 unit and 5 integration tests each), formatting, documented Clippy, Swift playlist checks, standalone verification and strict signing checks. An isolated AppKit window with four two-track albums showed four headings. Synthetic events selected C, then moving it up and dragging D above A produced D, A, C, B. A simulated native DSD256 linked queue retained its current track and bookmark when another album moved in both directions. The worker received queue edits only. Physical DAC playback and manual mouse testing remain open. See [reordering albums](TESTING.md#reordering-albums).

## Release 0.1.4 · December 24, 2026

[0.1.4 release notes](releases/0.1.4.md) cover build 5, based on the verified 0.1.3 source. This release integrates the temporary diagnostic instrumentation and addresses a startup issue captured with a DC-Elite playing native stereo DSD512. The first asynchronous feedback submission took 12.048 ms against a 10 ms lead. The first output frame was already in the past. The delay's underlying driver or scheduling cause remains unknown.

Before the correction the offline reproduction submitted frame 53,505,670 with −2.048 ms of modeled lead. Refreshing the bus clock before the first audio write produced frame 53,505,682 and all 32 consecutive writes. Tests cover native DSD256 and DSD512, unavailable clocks, feedback rejection, no feedback endpoint, trace wraparound, single-report delivery and separate retention budgets. USB acquisition, steady-state scheduling, decoding and transport selection remain unchanged.

Both locked offline profiles passed 248 unit and 5 integration tests each. Rust formatting, documented Clippy, Swift checks, standalone verification and strict code signature verification passed. The compressed image passed verification and a lossless round trip. Direct HFS+ extraction confirmed file bytes, executable permissions and the Applications link. The extracted helper started idle and quit cleanly. Installed binaries and the baseline CLI retained their original hashes.

Physical acceptance remains open. Follow the [hardware checks](TESTING.md#native-startup-and-failure-reporting). The separate mid-playback failure and startup rejections where the requested frame still appears ahead of the sampled bus frame remain unconfirmed cases. This release does not claim to resolve them.

## Release 0.1.3 · December 23, 2026

The owner requested a formal release of Phase 6.4. The [0.1.3 release](releases/0.1.3.md) uses the isolated `macos-gui` checkpoint `5542f1a` with package version 0.1.3 and bundle build 4. The installed test app and helper matched the Phase 6.4 binaries before packaging. No playback code, album grouping rules, dependencies, bundle identifier or data paths changed during promotion.

Both locked offline test profiles passed 234 unit and 5 integration tests. Formatting, documented Clippy, the macOS build, Swift checks, standalone copy and strict code signing passed. The compressed Apple silicon DMG passed image verification and a lossless round trip. Mounting is unavailable in this environment. Reading the HFS+ catalog directly verified all seven files, executable bits and the Applications link. The extracted app passed strict signature verification and its helper completed an idle handshake, stopped-status query and clean Quit.

The release was prepared in a separate checkout. The installed copy, old DMGs, baseline binaries and previous checkpoints remain untouched. The local annotated tag is `v0.1.3`. Public distribution is a separate step. No new hardware acceptance results were supplied. Retain the physical verification plan and the Phase 6.5 endurance work.

## Phase 6.4 · Playback responsiveness and DAC lifecycle · December 23, 2026

**Software verification passed. Physical acceptance remains open for Phases 6.2–6.4.** Use the isolated `macos-gui` tip containing implementation `7b4bf96` and this handoff. Its complete backup is `rust-in-peace-phase-6.4.bundle`. The parent development baseline is Phase 6.3 `cf11ee0`, including `c38801f`. The primary checkout still points to `b085f07`. Keep its working files, index and earlier backups intact. The accepted application and installers remain at their previous versions.

[Playback lifecycle verification](PLAYBACK_LIFECYCLE.md) records reproductions, command timings, callback ownership, recovery limits and the physical acceptance plan for [findings 5 and 6](PLAYBACK_ENGINE_REVIEW.md).

- Swift can send Stop or Quit during a pending operation. The helper retires interrupted work in request order. The old helper waited for the test to unblock storage at 750 ms. The revised helper answered in about 6 ms in the same artwork and metadata simulations.
- An interrupted seek can release the DAC owner while the reader remains blocked. Simulated active and paused DoP closes took 155 and 160 ms including the existing silence tail. Normal device shutdown time still depends on macOS and the driver.
- Core Audio now reports startup and cleanup errors together. If stop or deregistration fails, the helper retains the silenced callback storage until process exit. A failed unbind prevents reuse of that client. The worker, inspector and Quit path preserve reported handback failures.
- Both debug and release passed 234 unit and 5 integration tests. Formatting, documented Clippy, macOS build, Swift checks, standalone copy and strict signing passed. No physical failure injection or playback was performed. Prior app binaries, installers, baseline executables and local checkpoint hashes matched.
- Keep the freeze in place. Verify RU7 native DSD256 and DC-Elite native DSD512 and DoP256 using ordinary recordings before promotion. Check Core Audio PCM handback separately. Reserve extended endurance and the historical underrun investigation for Phase 6.5.

## Phase 6.3 · DSD source integrity · December 23, 2026

**Software verification passed. Hardware acceptance remains pending.** Continue from the Phase 6.3 `macos-gui` checkpoint in the isolated checkout or its complete bundle. It descends from verified Phase 6.2 `b201a86`, including the original [Phase 6.1 review](PLAYBACK_ENGINE_REVIEW.md). The primary checkout still points at `b085f07`. Its index and working files were left alone. The accepted release remains 0.1.2.

[Project instructions](../AGENTS.md) and the [roadmap](../ROADMAP.md) now prioritize NativeDSD.com DSF, personal SACD extractions and ISO playback through external DACs. Existing DFF, CUE, FLAC and PCM paths remain in the regression suite.

### Corrections and evidence

| Review scope | Reproduction before the fix | Verified behavior |
| --- | --- | --- |
| 4 · DSF accounting | A 17-sample resume landed at bit 0 instead of 16. Native capacity for 403 bytes was 100 words. A saved timestamp for word 15 could convert back to 14. | The sequencer forwards exact sample counts. Duration uses samples per channel divided by source rate. Terminal capacity rounds up to 16 or 32 bits. The native example now needs 101 words. A saved boundary round-trips, while the preceding representable time still selects the previous word. |
| 9 · DSF validation | A tiny stereo file could determine allocation size through an impossible stride. Truncation was only detected on read. | Before allocation, checked arithmetic locates the last required byte across all planes and compares it with data, file, metadata and physical limits. Only the last plane may omit its terminal padding. Large strides are read in sections of at most 4,096 bytes per plane. Standard groups keep one sequential read. A file shortened after opening still yields its complete prefix and an error. |
| 9 · SACD | Zero DST counts could accumulate data or be superseded. A stray continuation could be ignored. Overflowing track extents panicked in debug. | Track ranges are checked. Only an initial partial frame at track entry or seek can be skipped. DST assembly requires a nonzero five-bit count, consistent encoding, nonempty packets and completion before a new start. Surplus packets in the same sector invalidate the affected frame. Earlier complete frames remain available. |
| 10 · Imports | Seven invalid DSF bytes produced a playlist row. A broken ISO could discard other selections. A corrupt compressed first frame could pass the TOC check. | DSF layout is checked and the first SACD frame of each imported track is decoded offline. Tagless audio retains its fallback name and media fields. Readable entries survive mixed selections and folder imports. A wholly unreadable DSD selection reports an error without replacing the playlist. |
| 10 · Status | The scripted helper could publish an unknown state, nonfinite times, impossible positions, duplicate metrics or an invalid replacement index. | Swift checks the core snapshot against the proposed occurrence list before changing it or a bookmark. Invalid core data clears live readings. Invalid optional details are discarded separately. A native carrier alone cannot establish exclusive access. A delayed poll loses to a newer command. |

### Verification record

- The initial checkout passed 207 Rust unit tests and 4 integration tests. Regression cases were run before the corresponding changes. Test checkpoints include `e2e2fca`, `33293c9`, `03abd74`, `30cb835`, `8429ff4` and `aa4d401`. The final implementation is `c38801f`.
- The complete [documented commands](TESTING.md) passed. Both locked, offline debug and release runs passed **220 unit tests and 4 integration tests**, with zero failures or ignored tests. Formatting and Clippy passed with the existing DST loop allowance. The isolated macOS build, Swift regression script, standalone copy, system linkage, idle worker and strict signature checks passed.
- `src/sequence.rs` compares chronological bits generated independently of the packers, including both DSF bit orders, different channel contents, widths 16 and 32, resume and compatible joins. The only allowed tail is the missing portion of the final word, filled from the 0x69 pattern. Source, segment and output agreed on 1, 2, 2 and 3 DoP words for 13, 17, 31 and 33 samples respectively.
- A separate offline repeat of the review harness alternated 8,193 pairs of 13-bit DSF and 16-bit DFF. Both widths matched every one of 237,597 source bits per channel, 16,385 joins and 59,400 packed bytes including the terminal pad. The callback regression independently checked DoP marker phase. This exercises many transitions, not hours of device playback.
- DSF controls include one through six channels, DSD512, an 8,194-byte stride, omitted padding and an ID3 body over 8 MiB. SACD controls include a valid 31-packet compressed frame, separate and shared starts, continuation-only sectors, nonzero offsets and overlapping track boundaries. The independent predictor patterns and raw DSD references still match both packings. The original two-start seek returns all 2,352 expected DoP frames. Phase 6.2 mixed CUE rejection, separate files, FLAC seek identity, short tails and bounded spans remain green.
- `tests/PlaylistChecks.swift` uses a real idle helper, valid tagless DSF fixtures, temporary stores and a scripted helper for transport. Checks cover the existing 20-field media and 12-field status records, stopped zeros, native, DoP and PCM, simultaneous warnings, stale polls, invalid queue replacements and insertions, legacy stores and bookmarks.

### Compatibility and acceptance

Stricter validation can reject damaged rips that previously played a prefix. Nonstandard large DSF blocks incur extra seeks. SACD import performs one decode per track and cannot detect corruption later in the recording. Mixed imports log skipped sources on helper stderr without adding a new UI or protocol field. Missing Finder entries can also be filtered before dispatch. Status revision checks and stream IDs cannot identify every logically stale but otherwise valid unversioned reply. Clearing an invalid reading does not certify device release.

No DAC received test data. Before promotion, use known-good purchases, SACD extractions and representative raw and supported DST images. Check import completeness, displayed durations, bookmarks near the end, seeks through shared sectors, natural consecutive movements and signal-path readings. Repeat RU7 native DSD256, DC-Elite native DSD512 and DC-Elite DoP256 listening checks. Keep malformed and synthetic fixtures offline.

The previously accepted app executables, both baseline binaries, three installers, prior checkpoint archives and Phase 6.2 bundle retained their recorded hashes. No installation, packaging, publication or push took place. USB acquisition, matching, transfer timing, playback ring capacity, Core Audio ownership, worker architecture, transport selection and DST arithmetic remain unchanged. Findings 5–8, hardware lifetime work and dedicated DFF repairs remain deferred.

## Phase 6.2 · Reader corrections · December 23, 2026

**Local development checkpoint only.** Continue on `macos-gui` in the isolated development checkout or a fresh clone of its bundle. The primary checkout still has a stale branch and index. Do not use its HEAD as the release baseline.

### Reconciled starting point

- The primary branch and index were at `b085f07`. Its working files matched the contents and executable modes of the latest local checkpoint bundle at `08d4feb`, 59 commits ahead. The additional root copy of the review matched the review checkout. The primary working tree and index were left in place.
- The published fork's `macos-gui` reference also pointed at `08d4feb`. Upstream `dev` was `1701fd0`. Git transport could not resolve GitHub, so the remote tips were checked through the GitHub API and the local bundle supplied the objects. No upstream changes were incorporated.
- `08d4feb` changes only the README and status since accepted app commit `6f436c8`. The independent review commit `cab739e` descends from the same app checkpoint. Local merge `7a25513` retains both histories and adds only [the original Phase 6.1 review](PLAYBACK_ENGINE_REVIEW.md) to the release tree. Its SHA-256 is `6f14ba3d85a1561780508f21c27aeb9034e56623a74710b46d04c7154a309941`.

### What changed

| Reader | Decision and evidence |
| --- | --- |
| SACD | Include the last sector whose first start precedes the target. Scan for the exact requested frame and check subsequent timecodes before decoding. The original two-start image now lands at DoP frame 2,352 and returns the exact 2,352-frame suffix. Missing or repeated stamps produce an error instead of substituted music. |
| CUE | Explicit sheet import and opening a sheet track reject a file assigned both audio and data, including repeated declarations and replacement audio paths. Separate data tracks cannot overwrite audio indexes or tags. Audio-only boundaries and track numbers are preserved. The original audio control still begins at code −2,560,000. Existing standalone audio discovery still ignores unreadable sidecars. |
| FLAC | Check each block's first sample against the expected position before appending PCM. Use the encoded sample number for variable blocks and the nominal fixed stride for numbered blocks, including a short tail. Reject overflow and premature EOF. The original seek to 75 returns 21 stereo frames beginning at 147,200. A table claiming 63 for frame start 64 now fails before output. |

### Verification and handoff

The starting tree passed 198 unit and 4 integration tests. Seven focused cases failed before the fixes. The final debug and release runs each passed **207 unit and 4 integration tests** with the lockfile and offline dependencies. Formatting, Clippy with the existing DST loop allowance, the separate macOS build, Swift regressions, standalone copy and strict signature checks passed. The original Phase 6.1 reader probes were also rerun for these three findings.

Run `CARGO_TARGET_DIR=target/gui-build cargo test --locked --offline --bin dsd-rust -- reader::seek_tests` for the nine dedicated cases. The separate CUE metadata regression lives in `reader::cue::tests`. The tests compare both channels with known bit patterns or integer ramps. They cover 16-bit DoP payload and 32-bit native packing, shared and final sectors, offsets inside frames, nonzero track times, continuation packets, shared track boundaries, uncompressed DSD, fixed and variable FLAC blocks, short tails, both directions of incorrect sample/byte positions, tableless seeking and bounded CUE windows.

The primary status, both baseline executables, existing app executables, three installers and all prior checkpoint archives were rechecked unchanged. No package was replaced or published. USB, DST arithmetic, packing, queue, worker, preferences and UI code are unchanged. All other review findings remain deferred.

**Hardware acceptance remains open.** Synthetic discs cannot establish how often commercial images contain irregular timestamps. Before promotion, check known SACD images at bookmarks and shared track boundaries, mixed and ordinary CUE imports and a short-tail FLAC seek. Repeat the existing gapless listening checks on RU7 native DSD256 and DC-Elite native DSD512 and DoP256. This session did not acquire a DAC or measure its output.

## Rust in Peace 0.1.2 · December 22, 2026

Replaced the album copy submenu with **Move Album to Playlist**. The native pull-down creates the destination list on opening so playback updates cannot rebuild it under the pointer. Both playlist changes share one atomic write. Track order is preserved. A linked source queue becomes independent if the playing or bookmarked track moves. Track-level copying, audio files, playback engine and USB handling remain unchanged.

Tested with a separate SwiftUI window, temporary playlists and simulated playback. The submenu stayed available across clock updates. A pointer selection moved the test album to Concerts once, reducing the source from three albums to two while the playing title remained unchanged. Swift regressions covered invalid moves, linked queues, playback continuity at the command level and save failure. Formatting, Clippy with the documented exception, 198 unit tests and four integration tests per Rust profile, Swift checks and standalone verification passed. No DAC listening test was performed.

The local Apple silicon installer `target/gui-build/Rust-in-Peace-0.1.2-arm64.dmg` passed image verification, mounted bundle comparison, Applications link, strict signature and standalone copy checks. SHA-256 `829f5554ccf6badb894db0d5fe43247f52a2db4e5f6c79c07525edec8550ba9c`. The installed app was running and was left in place. On December 23 the owner approved publishing the 0.1.2 checkpoint and verified installer. The README includes the new download link, checksum and album move instructions.

## Rust in Peace 0.1.1 · December 22, 2026

Playlist and queue rows show the total track duration beside the source details. The optional field keeps older playlists readable. Visible rows can retrieve missing times when the media is available. To store durations for an older playlist before ejecting a drive, connect its sources and choose **Refresh playlist metadata**. No playback, USB or playlist location changes.

Formatting, Clippy with the documented exception, 198 unit and four integration tests per profile (debug and release), the macOS build, Swift regression checks and standalone verification passed. Coverage includes unequal cue tracks, old saved entries, missing durations, metadata refresh and offline restoration. The DSD512 header and helper both reported 195 seconds for track 13 of *Shaping Chopin*. This was a metadata check without playback or DAC acquisition.

Finder mounted `target/gui-build/Rust-in-Peace-0.1.1-arm64.dmg`. Checks passed for the checksum, Applications link, exact bundle contents, strict ad hoc signature and standalone copy from the volume. The owner approved the verified DMG for GitHub Release `v0.1.1` on `macos-gui`. The README links to the installer and includes the checksum. The app is ad hoc signed and has no Apple notarization. Quit the old app, drag the new app to Applications and choose Replace. The published 0.1.0 image and baseline CLI remain intact.

DMG SHA-256 `c7abf8e4a52f38afb120836dc14fd89734dc851c601707d29fdc5ccc723663b8`.

## Rust in Peace 0.1.0 disk image · December 21, 2026

`target/gui-build/Rust-in-Peace-0.1.0-arm64.dmg` contains the existing signed Apple silicon build for macOS 13 or later and an Applications link. Quit any running copy, open the image, drag Rust in Peace to Applications, and eject the volume. This is a local ad hoc build without Apple notarization. The owner approved distribution of the verified DMG as a GitHub Release asset for `v0.1.0` on `macos-gui`. The README includes the direct download, installation steps, signing status and checksum. The disk image stays outside Git history.

The compressed read-only HFS+ image was created from a staged copy. The first image failed strict verification because the image builder added default Finder icon coordinates to files inside the app. Those coordinates were cleared from the staged image catalog before final compression. Finder opened the corrected image. The checksum, Applications link, mounted file comparison, strict code signing and standalone tests on a copy from the mounted volume passed. Both executables retain the recorded release hashes. No DAC playback was initiated.

DMG SHA-256 `be4f3a388ba0491669d4e42be20c4b434d824a8bcced8118d4d5c66f46feda6a`.

## README refresh · December 21, 2026

The [README](../README.md) now starts with the macOS listening workflow and credits A.L. and the upstream dsd-rust project. It covers installation, albums and queues, playback formats, carrier rates, hardware limits, diagnostics, and terminal access. The standalone check passed after a fresh build. CLI help matched the documented commands, and the bundled MIT license matched the upstream file at `1701fd0`. Documentation only. No hardware playback test or publication was performed for this revision.

## Current macOS build · December 21, 2026

The owner approved publication of the full build on `macos-gui`. This checkpoint combines the 22 local commits through `f6601f9` with the incident report in `d2ac367`. It includes the [initial engine audit](CORE_ENGINE_AUDIT.md) as a historical record. See the [final quality review](FINAL_QUALITY_REVIEW.md) and the subsequent work recorded below for the disposition of earlier findings.

Before publication a clean checkout passed formatting, Clippy with the documented exception, 197 unit and four integration tests in each of debug and release, the macOS build, Swift regression checks and standalone verification. The installed application's signature and both executable hashes matched the release records. The original CLI hash remained unchanged. No additional DAC listening test was performed.

The Now Playing buffer underrun warning has the same accessible × button as the error banner. Dismissal is local to the displayed total on the current stream. The next increment or new stream can warn again. Normal polls, pause and gapless joins retain the dismissal. The separate volume warning, error banner, original worker status, [signal path](SIGNAL_PATH.md) and logs remain intact. The existing helper sends a combined warning in STATUS. The Swift view recognizes the trailing English underrun prefix, which must stay in sync with the bridge.

Launch `target/gui-build/Rust in Peace.app` again to load the Swift update. The release retains the signed Rust helper from 551eb14 byte for byte. Swift executable SHA-256 `bf3ce423c5e20b9b5f14f9ecbcade748e22d776aab6245eb26154a615fd0cc15`. The current source history is in `local-checkpoints/rust-in-peace.bundle`.

Swift regression checks cover dismissal, unchanged polls with and without details, pause, gapless advance, additional underruns, stream replacement, Stop, simultaneous volume and error messages, and retained diagnostic counts. Packaging, idle helper lifecycle, strict signing, formatting, checking, Clippy with the existing exception and 197 Rust unit plus four integration tests in each profile passed. No deliberate dropout was induced on hardware.

### Native DSD512 underrun near resume · December 21, 2026

The listener reported 333,394 carrier frames of silence on the DC-Elite during native stereo DSD512 DSF playback at 705,600 Hz. The first report at 21:05:30 JST recorded 3,157 frames near 2:39 of track 12. The later snapshot of track 13 showed the cumulative total, approximately 472.5 ms. These observations do not identify the cause of the delay or distinguish one continuous gap from multiple shorter gaps. No buffering, USB or playback settings changed.

The listener paused for about 85 seconds before the first report. The macOS playback assertion ended at 21:04:05 JST. Its successor ended at 21:11:11 after 5:41, placing resume around 21:05:30, the second of the first underrun report. This is an inference from second-resolution system records. Track 12 was 158.944 s into a 262.2 s DSF on Arion. The incident began well before the track boundary.

A disposable offline test called the native Engine::fill with a full 352,800-frame stereo ring at 705,600 Hz. Simulating 85 seconds paused left the queue intact and the counter at zero. A second of regular refill and another 500 ms without refill delivered the expected bytes. Extending the refill interruption to one second counted 352,800 missing frames. The test simulated a delay and did not reproduce the underlying hardware conditions. No player or system settings changed.

If this recurs, compare the same passage after a similar pause from internal storage and Arion. Check the queue before resume and the underrun count afterward. The existing logs do not measure read latency or reader scheduling, so neither drive wake-up nor a delayed reader is established.

## USB Events promotion · December 21, 2026

The owner approved the USB Events build for daily use on both DACs. Launch `target/gui-build/Rust in Peace.app`. The installed bundle contains the exact tested executables from `098f569` and retains the previous app directory, bundle identifier, playlist store and preferences. The matching code is in the main project. Restore the combined macos-gui source history from `local-checkpoints/rust-in-peace.bundle`. Paths to previous test apps and temporary checkouts in the session notes below are historical.

- Swift executable SHA-256 `7260404851ca3f9b453fbf3d681341b638b7a14687953ce10542499c932ae8b8`.
- Rust helper SHA-256 `9a5a3fef306a46f2224e92543a01ca05d0b49cc8704ac4e3893033e4d572a9e4`.
- The clean source build passed formatting, checking, Clippy with the documented DST exception, 197 unit and four integration tests in each of debug and release, Swift tests and standalone packaging. The locally rebuilt executables had different hashes. The installation uses the tested binaries, verified against the entire signed candidate. The installed copy passed the Swift tests, standalone checks, signing and idle helper lifecycle. No new playback was initiated during promotion.
- Standalone test apps, temporary builds, simulations, generated test fixtures and diagnostic-only bundles are retired. Retain the Phase 4 checkpoint, baseline CLI, recovery archives, source tests and normal app data. Access restrictions prevent removing test-only preferences and old traces under the user's Library. The production copy keeps the approved build's local USB timing reports.
- The listener's two-device switching results and five first-attempt USB claims are recorded below. The separate RU7 DSD256 scheduling miss remains open. DSD512 on that unit is an observation outside its published specification. No USB scheduling, data conversion or audio changes were made during promotion.

## Session 1 · December 9, 2026

The source checkout is on `macos-gui`, based on `1701fd0`. At the start of this session, the branch contained the previous uncommitted SwiftUI app, Rust bridge, shared playback worker, DAC-release regression fix, and saved manual playlists. The checkpoint captures that foundation and Session 1 as one local commit.

| Area | Delivered |
| --- | --- |
| Artwork | Embedded DSF and DSDIFF ID3 and FLAC PICTURE artwork. Scoped sidecar lookup for audio files, cue sheets, SACD images, and multi-disc album folders. Thumbnails are generated on demand with ImageIO. |
| Classical metadata | Album artist, composer, conductor, orchestra or ensemble, soloist, work, movement and movement number, disc number, track number, date, and genre where supplied. Existing playlists can reread metadata in place. |
| Albums | Adjacent playlist tracks are grouped by folder and album. The disclosure chevron to the left of the album title expands or collapses its tracks. Album headings scroll with their tracks. Imports and the album menu support disc-and-track sorting, and playlist rows show disc, track, file type, and source sample rate. |
| Queue | Double-clicking a playlist track replaces the queue and plays from that track through the end of its album section. The queue view supports play, reorder, remove, and clear. Tracks and albums can play next or append during playback. Repeat supports off, track, and queue. |
| State | The playlist selection, queue, repeat mode, output UID, track, and position persist. Playback resumes only on an explicit action. For old playlists, missing new metadata and playback fields are valid. |
| Seeking | Click the progress bar to jump or drag to preview a timestamp before seeking on release. Seeking preserves the current playing or paused state. |
| Appearance | The app and its native panels use dark mode. The UI emphasizes usable controls and track information. |

The playback worker owns queue advancement and the DAC. Swift owns playlist persistence and maps queue edits by occurrence ID. Resume seeks before the output starts. It initializes progress and prefill from the landed frame. The USB transfer implementation and audio packing remain at the existing design.

## Verification

- Rust format, 147 Rust tests, the Swift playlist, artwork and state checks, the release build, and codesign verification passed on arm64 macOS 27.2.1. Clippy passed with the existing `needless_range_loop` lint excluded. Strict Clippy reports that inherited lint in [the SACD decoder](../src/reader/sacd/dst.rs).
- The detailed import protocol listed 227 tracks from 21 real SACD images. Bin Hu's DSD256 DSF supplied the Bach composer tag and a 366,770-byte embedded cover. The app showed the cover and the refreshed classical metadata in dark mode.
- The app ran Bin Hu's *Prelude* on the Cayin RU7 as stereo DSD256, using native USB at 352,800 Hz. After pause and Quit, relaunch restored the output UID, queue, and the 0:04 bookmark while stopped. The explicit Resume button returned to DSD256 around 0:04. Stop returned the transport to idle. Play Next inserted a duplicate track immediately after the playing occurrence while the native playback clock continued.
- The no-hardware startup check observed only `HELLO` and `DEVICES` before user input, and checked the explicit resume offset and the final checkpoint written on Quit. The repeat advancement policy is covered by a Rust test.
- The playlist checks cover separate folders with matching album tags and Finder source resolution for audio files, cue tracks, and SACD images. In the rebuilt app, the saved *Ciaccona* entries appeared in two folder-based sections, and **Reveal in Finder** selected the original DSD256 *Adagio* file.
- The disc-and-track sort passed the Swift playlist checks, including sorting a manually reordered album and importing into an existing album section. Sample-rate checks cover DSD64, DSD256, and FLAC PCM. Saved entries from the previous display update their sample rate on demand.
- The scrubber passed click, drag, and paused-seek checks in an isolated macOS fixture. The bridge recorded one absolute seek per gesture. The Rust tests cover absolute time and endpoint clamping. A scrub on the physical DAC remains part of the hardware checks.
- An isolated macOS fixture confirmed that album rows collapse and expand, the first heading scrolls offscreen, and collapsing an album with its track playing leaves the transport running.
- The validated CLI at `target/release/dsd-rust` has SHA-256 `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`, identical to the pre-session hash.

## Limits and handoff

- Albums from separate source folders appear separately. Recognizable disc subfolders can share the enclosing album folder. Interleaving tracks manually creates separate sections in playlist order. Tracks without a disc tag use the disc folder number or Disc 1. Unnumbered tracks sort after numbered tracks on the same disc. An explicit metadata refresh keeps existing order.
- Artwork depends on supported embedded picture fields and image files in the recording's immediate album folders. SACD cover art uses local images. Oversized or invalid artwork falls back to a local cover or a placeholder.
- The resume position follows each source's seek granularity. An unexpected application exit can lose up to roughly five seconds of progress. Stop and natural completion clear the bookmark.
- Manual hardware sign-off remains for audible quality and the RU7 panel during resume, DAC availability from another app after relaunch and release, repeat at real track boundaries, and current-build DoP and FLAC playback. Follow [TESTING.md](TESTING.md).
- Session 2 covers gapless playback and reliability. Session 3 covers interface refinement and macOS integration. Session 4 covers independent review and final validation.

The primary checkout includes the initial Session 1 checkpoint. Its Git metadata is read-only to Codex, so follow-up checkpoints are recorded locally on `macos-gui` in `target/session1-checkpoint`.

## Phase 3 · Playback engineering and reliability · December 10, 2026

Phase 2 was reported manually tested and saved. The working files matched its local checkpoint `df1ce90` before implementation. The original roadmap calls the present work session 2. The verified CLI executable remained in its original location.

| Area | Delivered |
| --- | --- |
| Compatible transitions | One live stream across equal source formats for native USB, DoP and PCM. The feeder joins per-channel DSD bits across reader, file and subslot boundaries. DoP marker phase survives transitions. PCM retains source codes and rate. |
| Queue and transport | One timeline serves all three frontends. Queue occurrence identity, repeat, elapsed time, seek, pause and skip operate on the output cursor. A change to already-prefetched successors triggers a controlled flush and refill. |
| Device handling | Exact UID reattachment for Core Audio, guarded native device selection, early Core Audio rollback registration, joined readers on failed startup, native packet checks, completion watchdogs and explicit user retry. |
| Diagnostics | SwiftUI can copy the live helper's versioned diagnostic snapshot. Buffer starvation is reported in carrier frames. USB submission, disconnect, short packet, reader and format errors end playback with a reason. A failed session preserves the last GUI bookmark. |

**Automated and software checks.** On arm64 macOS 27.2.1 the pre-change suite passed 149 Rust tests. The new suite passed 161 (160 unit and one bridge integration). A stereo DSF fixture crosses file, bit, carrier-word and reader-block boundaries with both DSF bit orders. An independent per-channel bit reference matches the unpacked native payload and the rendered DoP device buffers, including alternating markers. Other checks cover FLAC codes, truncated input, incompatible rates, missing successors, duplicate occurrence edits, repeat and seek after read-ahead, blocked feeder cleanup, stopped worker state, a dead callback and short/failed USB packets. The Swift checks passed, including an injected disconnect, passive device refresh, explicit resume and Stop. The release app built and passed strict codesign verification. Rust formatting and Clippy passed with the pre-existing SACD decoder exception documented in TESTING.md.

The rebuilt CLI identified the stereo FLAC fixture as 64 frames of 44.1 kHz, 16-bit PCM. TUI rendering and controls have automated coverage. An interactive TUI smoke launch in this execution environment could not resolve a default Core Audio device (HAL `!obj`), so physical CLI/TUI playback remains in acceptance. The baseline CLI SHA-256 is still `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`.

**Hardware status and limitations.** No physical DAC playback or capture was performed for this revision. Prior RU7 results describe the earlier build. Compatible natural transitions can stay continuous while the reader keeps up. Disk or decoder starvation can still cause a reported underrun. Device buffers already submitted at the instant of a manual edit or seek cannot be recalled. Rate or carrier changes require renegotiation. A native USB error with uncertain delivery stops playback, since retrying that packet could duplicate audio. Some USB controllers may differ in how they report completed byte counts. Check normal RU7 output on this build before accepting the stricter packet checks. Duplicate USB devices with indistinguishable vendor/product IDs are rejected. The inherited timeout path retains unreturned DMA buffers until helper exit. Playback diagnostics describe host-side delivery and cannot establish analog output timing or signal lock.

**Remaining work.** Complete the [RU7 acceptance procedure](TESTING.md#phase-3--cayin-ru7-acceptance) for native DSD256 and DSD64 DoP, mixed-format relock, unplug/replug, and handoff to both Apple Music and Pine Player Pro. Record the revision-specific hardware results before promoting this build to the hardware baseline. The signal path inspector UI, wider macOS integration and independent final review remain in later sessions.

### Phase 3 follow-up · December 10, 2026

Continued from the local playback checkpoint `e010b3b` while the RU7 was unavailable. Fixed seeking into a short final block in a fixed-block FLAC with a seek table. The regression requested frame 75 of a 96-frame stereo recording and previously returned frame 64. It now checks every PCM sample from frame 75 through the next queued recording. The Core Audio and native USB feeders now check for a pending seek while holding the source lock. A scrub also checks its queue index against the same playback position used to choose the target track.

**Software verification.** All 163 Rust tests passed (162 unit and one bridge integration). A new stereo DSF cue-sheet test exercises DSD64 with the DoP word size and DSD256 with the native word size. After read-ahead and a seek into the second movement, it compares both channels through the third movement against the original bits, including the partial final byte. The existing DoP marker and native payload tests also passed. Rust formatting, Clippy with the documented exception, Swift playlist and playback-state checks, the release build, and strict codesign verification passed on arm64 macOS 27.2.1. The bundled helper and macOS both identified the FLAC fixture as 96 stereo frames at 44.1 kHz and 16 bits. The preserved CLI matched its recorded SHA-256.

**Hardware handoff.** The listener deferred physical acceptance until after travel. The Cayin RU7 listening, panel, relock, disconnect/reconnect and other-player handoff results remain open for this build. Use the Phase 3 acceptance procedure above when the DAC is available.

### Independent review of playback checkpoint `87e3a6c`

**Disposition.** Keep Phase 3 open. Two software findings were reproduced with the release helper. Four additional findings follow from tracing the output, shutdown and diagnostic paths. Physical acceptance remains deferred until the listener has the RU7.

| Priority | Finding | Repair and verification |
| --- | --- | --- |
| High | A compatible FLAC cue transition opens a fresh decoder and seeks from the beginning when the file has no seek table. In a synthetic 24-bit, 192 kHz stereo album, opening a cue index at 60 minutes took 0.937 and 0.948 seconds on successive runs. The GUI queue holds 0.5 seconds. The timing used the same cue reader through the helper's MEDIA_RATE command. Audio output was idle. | Carry the decoder across adjacent spans of the same file, preserving the unread suffix of the boundary block. Test that two contiguous spans consume the original PCM codes with no prefix re-decode. |
| High | Core Audio format negotiation waits for the rate alone. On a same-rate layout change, the old format can satisfy the wait before the hardware adopts the requested encoding. The callback can then retain an obsolete sample layout. | Wait for the selected physical layout and corresponding virtual layout. Test a device abstraction that adopts a new encoding after several reads at the same rate. |
| High | The GUI and TUI worker cannot interrupt startup. Stop and Quit use the same command queue as the blocking open and prefill. The worker's startup cancellation flag has no writer, and the GUI waits for Play to finish on Quit. A stalled reader can keep shutdown waiting after Core Audio has been acquired. | Signal cancellation outside the worker queue. Exercise Quit and Stop while acquisition and prefill are pending and verify that ownership is released. |
| High | Native release closes the USB interfaces, then reports a failed attempt to re-enumerate the device only in debug logging. Stop can report normal completion while the DAC is still unavailable to another player. | Propagate handback errors on explicit teardown and keep a best-effort Drop path. Exercise failed re-enumeration in software and confirm availability to both other players on the RU7. |
| Medium | The native USB watchdog checks output completions only. An explicit feedback endpoint can stop delivering valid updates while output callbacks continue. The engine then keeps scheduling from its last clock estimate. | Track the age of valid feedback when that endpoint exists. Test stalled feedback with healthy output callbacks. |
| Medium | When a selected output cannot be resolved, PLAY returns the correct error before creating a worker. An immediate DIAGNOSTICS request returns stopped state and an empty error. This was reproduced with a missing output UID. | Preserve the failed acquisition in the helper and cover PLAY followed by DIAGNOSTICS in the bridge test. |

**Checks.** All 162 Rust unit tests and the bridge integration test passed. Swift playlist and playback-state checks, Rust formatting, Clippy with the existing SACD lint exception and strict app codesign verification passed. The baseline CLI matched its recorded SHA-256. The review made no playback-code changes and acquired no audio device.

### Repairs following the independent Phase 3 review

All six software findings from the review of `87e3a6c` have been addressed. The local implementation builds on review checkpoint `a94da73`.

| Review finding | Change and software evidence |
| --- | --- |
| Late FLAC cue joins | Contiguous spans in the same cue sheet and media file reuse the decoder and the remaining samples of its current block. A tableless stereo FLAC with a distinct code in every frame passed two within-block joins at frames 588 and 1176. The test renamed the source after opening it and compared all 1,536 frames across both channels. |
| Same-rate format changes | Core Audio waits for the requested physical and virtual representations and rechecks both before starting the callback. A simulated stream returned the previous layout twice at the correct rate. Playback setup waited for the requested encoding. |
| Stop and Quit during startup | Both controls signal the worker directly. SwiftUI polls the pending start and provides a Stop control during acquisition. A real Rust worker completed Stop and Quit while a FIFO reader was blocked. Other tests covered cancellation during format negotiation and simulated prefill, a fresh Play after Stop, and the Swift controls with a pending helper. |
| Native DAC handback | Explicit teardown propagates a failure to reopen or re-enumerate the DAC, including after a playback failure. The CLI and TUI return teardown errors, the GUI reports a failed Stop and Quit displays a release error before closing. Injected failures exercised error composition, Swift Stop and Swift Quit. |
| Stalled USB feedback | Native output checks the age of valid clock feedback whenever the device exposes an explicit feedback endpoint. A regression kept output completions healthy while feedback expired and also checked operation without that endpoint. |
| Lost acquisition diagnostics | The helper retains the error when the selected output cannot be resolved. The bridge integration test requested an unavailable UID through both playback commands and verified that diagnostics returned the exact error. |

**Verification.** On arm64 macOS 27.2.1, 169 Rust unit tests and one helper integration test passed, including native DSD payload continuity, DoP markers, PCM codes, queue transitions and TUI rendering. Swift playlist, artwork and playback-state checks passed. Rust formatting, Clippy with the existing SACD exception, the release app build and strict codesign verification passed. The bundled CLI and macOS both read the new FLAC fixture as 1,536 stereo frames at 44.1 kHz and 16 bits. The preserved CLI still has SHA-256 `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`.

**Limits and handoff.** Direct seeks into a FLAC without a seek table can still require decoding its prefix. A reader blocked inside an OS file operation can remain alive until that operation returns or the helper exits. It owns no audio device. An in-progress system device call and hardware restoration can still take time after cancellation. USB feedback and handback failures were simulated. No physical DAC playback, listening or digital capture was performed. RU7 lock across native DSD256 and DSD64 DoP joins, format changes, interruption during acquisition, unplug/replug, and handoff to Apple Music and Pine Player Pro remain open until the listener returns. Use the [RU7 acceptance procedure](TESTING.md#phase-3--cayin-ru7-acceptance), including the two added review checks.

### Stop control and local checkpoint backup

The transport shows **Starting…** during playback startup. Its usual **Stop** button cancels startup and also stops playing or paused audio. Escape still cancels startup from the player window. If playback starts from the queue sheet, **Done** returns to the transport while acquisition is pending.

The release app built and passed strict codesign verification. The Swift checks passed for the Stop control's availability, startup status and cancellation. All 170 Rust tests passed. The preserved CLI matched its recorded SHA-256. The RU7 acceptance procedure now uses the same Stop button.

A full local Git bundle at `local-checkpoints/macos-gui.bundle` protects the history of playback checkpoint `69c2a03` and this UI update from Cargo build cleanup. To restore the bundle into a new directory, run `git clone -b macos-gui local-checkpoints/macos-gui.bundle recovered-player` from the project root.

### Playlist multi-selection and automatic output selection · December 14, 2026

**Hardware acceptance.** The listener reported that the preceding Phase 3 physical tests passed on the Cayin RU7. The report covers the prior build as a whole. Individual recording, transport and panel observations were unspecified.

**Playlist changes.** Command-click and Shift-click select multiple track occurrences. Right-click offers removal, copying and queue actions in playlist order. Delete and minus remove selected playlist entries. The arrows move each selected group by one place. Files stay on disk and duplicate occurrences remain individually addressable. On relaunch, the first selected track is restored.

**Output changes.** The player follows newly connected outputs and falls back to the macOS default when its selection disappears. It preserves an available saved preference at launch. During a stream the picker labels a pending choice **Next output**. The active session keeps its device until an explicit playback change or disconnection. A native USB claim and return can temporarily change the Core Audio list, so the app tracks the active UID and guards against a returning DAC displacing a newly chosen output.

**Verification.** All 169 Rust unit tests and the helper integration test passed. The Swift tests passed for batch moves, removal of duplicate occurrences, persistence, output changes with identical names, default fallback, native ownership, disconnection, reattachment and handback. The release build, strict codesign verification, Rust formatting and Clippy with the existing SACD exception passed. The baseline CLI SHA-256 matched its recorded value. The new device checks used simulated lists. The [manual checks](TESTING.md#playlist-selection-and-automatic-outputs) cover native macOS gestures and real device changes for this revision.

**Physical acceptance.** On December 14, 2026, the listener reported that physical tests passed on build `cd70d1a`, which includes playlist multi-selection and automatic output selection.

### Automatic playback diagnostics · December 14, 2026

The desktop player, CLI Play and TUI now save private local reports in `~/Library/Logs/DSD Player/`. **Help → Show Diagnostic Logs in Finder** opens the directory. Reports cover playback command and worker errors, acquisition, output release warnings, underrun bursts, Rust panics and unexpected process exits. Reports include the last available source, transport, output and playback counters. The app records helper launch failures and preserves the helper snapshot on fatal signals. A managed helper reports a lost app connection. A later launch recovers abandoned snapshots and prunes the history to 30 reports. There is no upload or audio capture.

**Software verification.** All 170 Rust unit tests and four integration tests passed, including native DSD payload and DoP marker continuity. Isolated tests covered a simulated DSD64 DoP underrun and panic, unavailable output, CLI errors, file permissions, retention, managed EOF, normal Quit, concurrent processes and recovery after killing a helper. Swift playlist, artwork, playback-state, missing-helper and fatal-signal checks passed. Rust formatting, Clippy with the existing SACD exception, the release build and strict codesign verification passed. The preserved CLI matched its recorded SHA-256.

**Device and playback scope.** The restricted environment listed no outputs. With access to the Mac's actual output list, the bundled helper resolved Cayin RU7 Playback and attempted to open a deliberately absent DSF. One report recorded the filename, selected output and file-open error. The failure occurred before audio format identification or device acquisition. No transport was started and no listening test was performed for this revision.

**Limitations and handoff.** This change cannot reconstruct earlier incidents. Reports require a writable log directory. A hard exit may leave only the last checkpoint, normally within five seconds during active playback. Native crash stacks may require the matching macOS diagnostic report. Review paths and device identifiers before sharing logs. Follow [Automatic diagnostics](TESTING.md#automatic-diagnostics) to check a future failure on the rebuilt app.

### Native USB scheduling · December 14, 2026

**Observed incident.** At 23:19:44 JST the desktop helper recorded an output scheduling failure at 434.562 seconds on a stereo DSD256 DSF through Cayin RU7 Playback, native DSD at 352800 Hz. The last snapshot showed zero feeder underruns. The macOS USB controller logged repeated late requests and a final burst of rejected submissions, followed by an API reset and RU7 re-enumeration. The SDK identifies `0xe00002ee` as `kIOReturnIsoTooOld`. The logs establish an expired audio request. They do not identify the cause of the delay or the endpoint for each earlier rejection.

**Changes.** Clock feedback now checks the current bus frame before each read. Native output schedules 48 ms instead of 32 ms to accommodate brief callback delays. This adds up to 16 ms of submitted audio to account for during manual transport changes. An expired output request stops immediately without replaying or moving samples. A duplicate error from worker monitoring and session teardown is shown only once. Distinct DAC release errors remain visible. The next failure report includes USB timing and feedback counters when the engine can collect them.

**Verification and limits.** All 174 Rust unit tests and four integration tests passed, including simulated late feedback, expired writes, same-frame retries, error composition, native payloads and DoP markers. Formatting, Clippy with the existing SACD exception, the release build, Swift checks and strict signature verification passed. The preserved CLI hash was unchanged. The new timing window is a mitigation. Physical playback of this revision remains unverified. Follow the [native USB deadline regression](TESTING.md#native-usb-deadline-regression) on the RU7.

### Second native USB deadline incident · December 14, 2026

**Evidence.** At 23:48:26 JST the RU7 stopped 118.135 seconds into the fourth queued recording, a stereo DSF at DSD256 using native USB at 352800 Hz. The report from the 48 ms build recorded 89,713 microseconds between output completion callbacks. The next requested bus frame was 7709382 and the sampled bus frame was 7709423, a 41 ms difference. There were zero reader underruns and zero rejected feedback submissions. macOS reported display wake at 23:48:26.514 and the late USB submission at 23:48:26.600. The RU7 reset and re-enumeration followed. The timing suggests a display-wake test case. It does not establish why the callback was delayed.

**Changes.** The native USB thread requests user-initiated priority for its own lifetime. The player submits 32 consecutive four-millisecond transfers and reserves at least 136 ms in the native reader queue. The default reader queue stays at 500 ms. The extra 80 ms of submitted audio may affect how quickly manual controls are heard. Expired or uncertain output still stops playback. Core Audio, DoP and the audio encoders are unchanged.

**Software verification.** A deterministic replay of the measured delay failed with the previous 48 ms schedule and passed with the new 128 ms schedule, including 22 consecutive catch-up submissions. The isolated scheduling-priority check and small-buffer prefill checks passed. All 177 Rust unit tests and four integration tests passed, including the native payload and DoP marker checks. Rust formatting, Clippy with the existing SACD exception, the release build, Swift checks and strict signature verification passed. The baseline CLI SHA-256 matched.

**Hardware handoff.** No physical playback was started on this revision. A software timing model cannot establish how the controller handles the longer queue or cover arbitrary system stalls. Repeat the [display-wake and playback checks](TESTING.md#native-usb-deadline-regression) with the RU7.

### RU7 playback confirmation and album controls · December 15, 2026

**Listener verification of `c8e77ee`.** The listener completed the entire album without interruption while the display slept and woke multiple times. This was the follow-up to the Cayin RU7 native DSD256 DSF test at 352800 Hz. The earlier logs establish a missed USB scheduling deadline during a display wake. The successful run supports the 128 ms change in that scenario. The exact source of the callback delay remains unknown.

**Interface changes.** Help → Copy Playback Diagnostics replaces the button in the details pane. Automatic reporting continues unchanged. The new button beside the playlist menu collapses all current album sections when any are open and expands them when all are closed. Hidden track selections clear to avoid editing invisible rows. Double-clicking an album heading uses the existing Play album path to replace the queue and start the first track in playlist order, including from a collapsed heading. The audio engine and USB scheduling were unchanged.

**Software verification.** All 177 Rust unit tests and four integration tests passed, including the native payload, DoP marker and display-wake simulations. The expanded Swift checks passed for mixed visibility, identically named sections, isolation across playlists, active queue replacement, persistence and the exact start command. An isolated SwiftUI window with synthetic recordings and a simulated output verified both button states, double-clicks on collapsed and expanded albums, queue contents, the playing details pane and both Help commands. Rust formatting, Clippy with the existing SACD exception, release build and strict codesign verification passed. The preserved CLI SHA-256 was unchanged. No physical playback was started during these interface checks. See [Album controls and diagnostics](TESTING.md#album-controls-and-diagnostics).

### Dismissible playback errors · December 15, 2026

The **×** at the right edge of the error banner clears the displayed message. Its tooltip and accessibility label read **Dismiss error**. It sends no playback command and leaves diagnostic files intact.

An isolated SwiftUI test with simulated DSD64 over DoP at 176400 Hz confirmed that playback continued, the banner stayed hidden through progress updates and a new occurrence of the same error appeared again. No physical DAC was used. All 177 Rust unit tests and four integration tests, Swift checks, formatting, Clippy with the existing SACD exception, release build and strict signature verification passed. The baseline CLI hash was unchanged. See [Automatic diagnostics](TESTING.md#automatic-diagnostics) for the manual log check.

### Stale error after reconnecting the DAC · December 15, 2026

**Listener report on `277a0dd`.** After dismissing a missing-DAC error for a Schubert SACD track, the listener connected the Cayin RU7 and played Bin Hu's *Prelude* (DSD256 DSF, native DSD at 352800 Hz). The earlier message returned during successful playback.

**Fix.** The helper retains the previous failure for diagnostics until the next start. Swift now ignores that historical error when a queue or repeat edit begins and ends stopped. New playback attempts and edits that interrupt active playback still report failures. Audio and logging are unchanged.

**Verification.** The Swift test reproduced the stale banner before the fix and passed afterward with simulated output removal, repeated failed starts, dismissal, reconnection, playback of a different track and progress polling. It also checked a release failure during an active queue edit. The bundled helper retained one simulated missing-device failure in queue, repeat and diagnostics replies and wrote one log. All 177 Rust unit tests and four integration tests passed, including native payload and DoP marker checks. Swift checks, release build, signature verification, formatting and Clippy with the existing SACD exception passed. The baseline CLI hash matched. The updated build awaits the [physical reconnect check](TESTING.md#automatic-diagnostics).

## Phase 4 · Session 3 · Rust in Peace branding · December 15, 2026

The owner approved the [visual preview](../macos/branding/Preview.png) before integration. The application name is **Rust in Peace**, the tagline is **Bit-perfect. World imperfect.**, and the icon is **The Analogue Within**. [Branding](BRANDING.md) records the palette, sine-derived one-bit pattern, size-specific artwork, wordmark and regeneration steps. The new bundle is `target/gui-build/Rust in Peace.app`. It retains the existing identifier, playlist and log paths. Quit the previous app before opening the new one.

**Verification.** The SVG and 2048-pixel PNG were generated locally. macOS packaged and extracted all ten icon representations. The legacy 16- and 32-pixel 1× entries showed small color differences after extraction. Their original PNGs are preserved. The About panel uses the original 1024-pixel PNG and native text. An isolated SwiftUI run with a simulated output verified the app menu, window title, artwork, accessible labels, panel close and reopen, and stopped state.

The release build, Swift checks, strict codesign verification, formatting, Clippy with the existing SACD exception, 177 Rust unit tests and four integration tests passed. The new bundled Rust helper matched the previous build byte for byte and the validated CLI hash was unchanged. No physical DAC playback or live playlist migration was performed. See the [upgrade checks](TESTING.md#branding-and-upgrades). This increment covers branding only.

### Dragging playlist albums · December 15, 2026

Drag an album title to move its complete section. The insertion line follows album boundaries, including over expanded tracks and below the last album. A move saves once on release and keeps the current track order, visibility and selection. The existing menu moves use the same operation. A linked queue receives the new occurrence mapping, while an independent queue keeps its order.

**Verification.** In an isolated macOS window with synthetic tracks and simulated native DSD256 status at 352800 Hz, expanded, collapsed and mixed sections moved in both directions. Checks covered drops over tracks and below the last album, cancellation outside the list, empty selection, the chevron, double-click playback, moving a playing album and persistence after relaunch. Swift tests covered duplicate occurrences, identical album titles, invalid and unchanged positions, independent queues and linked queue updates without a new START. The release build, strict codesign verification, Swift checks, Rust formatting, Clippy with the existing SACD exception, 177 Rust unit tests and four integration tests passed. The bundled helper and validated CLI are unchanged.

**Limits.** The title overlay requires an AppKit table backing the SwiftUI list. The album menu remains available independently. Existing grouping rules still combine adjacent tracks with the same album key. Edge scrolling on a long playlist, Escape cancellation and real RU7 playback remain [manual checks](TESTING.md#reordering-albums).

## Phase 4 · December 15, 2026

The owner signed off Phase 3 on December 14. The approved artwork and playlist workflow remain in place. Phase 4.1 introduces reusable dark styling, a flexible cover beside the recording title and artists, details below, separate playlist and queue counts, revised controls and window frame restoration. A separate initial review copy lives under `target/gui-build/Phase-4.1`. Release build, strict signature check and Swift checks passed. The isolated macOS preview showed the long title, cover fixture, queue and playing marker after Space with simulated DSD256. No hardware playback or owner visual acceptance inferred.

### Phase 4.2 · Inline signal path

The existing 250 ms poll substitutes STATUS_DETAIL when expanded. The helper returns one coherent snapshot. DeviceInfo now carries stream identity, stream channels, storage width and native claim measurements. These observations do not change the render callbacks, payload, stream selection or acquisition policy. Detailed engineering readings are collapsed initially. Per-sector SACD compression, physical lock, post-release driver state and lifetime error totals are unavailable.

The Swift test initially caught a changed pending-state label. Restored “Starting…” and reran successfully, including synthetic native, DoP, PCM, join, seek, error and inspector command checks. Release build, strict signing, formatting, Clippy and 177 + 4 Rust tests passed. Physical verification remains open.

### Phase 4.3 · macOS integration

Added native File and Playback shortcuts, a Dock menu, alternate Finder file associations, media commands, Now Playing and playback-only idle system sleep prevention. Explicit sleep requests Stop. The UI passes its existing thumbnail to MediaPlayer. Only an active or paused queue occurrence accepts remote commands. No automatic Play on open, connect or wake.

Release build, signature and Swift checks passed. Tests covered Finder delivery before startup and during import, directory rejection, stale and idle remote actions, pause, absolute seek, activity token lifetime and sleep Stop. The isolated macOS fixture verified Space, Command-I, diagnostics disclosure, unavailable readings, zoom/restore, Command-period, space in a playlist name and Quit with simulated DSD256. A placeholder appeared once during the first integration run. A repeat run rendered the 512-pixel fixture correctly. Recheck artwork under rapid switches. Actual media key routing, Dock, sleep/wake and external DAC checks remain manual.

### Phase 4.4 · Standalone application and live RU7 observations

The signed app bundles the original MIT license, approved icon, About artwork and Rust worker. No ID or store migration. A standalone copy in a private temporary folder launched and quit with the real helper. It restored seven album sections, 105 tracks and an eight-entry queue, selected the RU7 and stayed idle. Comparing parsed JSON before and after Quit showed identical playlists, selection, queue, repeat and output. Serialization order changed. This store had no bookmark. Automated fixtures cover bookmark restoration.

With the owner's permission, a separate local test window used a four-track copy of playlist entries and the exact release helper. The test window had a different ID and store. These are host observations with the physical Cayin RU7 attached on December 15, 2026.

| Source | Reported path | Observations |
| --- | --- | --- |
| Karl Bohm, Schubert Symphony No. 9, movement 1, SACD, stereo DSD64 at 2822400 Hz | DoP over exclusive Core Audio, 176400 Hz, 24-bit integer | Stream 1, 512-frame device buffer. The device mixing switch was unconfirmed. Seek +5 seconds and Pause retained the ID. Stop cleared the live path. |
| Bin Hu, Ciaccona, Prelude, DSF, stereo DSD256 at 11289600 Hz | Direct native USB, 352800 Hz, 32-bit integer | Stream 2, 2d87:c002, control 0, stream 1, alt 4, OUT 0x01, feedback descriptor 0x81. This acquisition took 56.9 ms in one attempt and eight polls. Seek +5 seconds and Pause retained the ID. Stop cleared the live path and the RU7 appeared in the output list. |

Both brief runs reported zero underrun frames and zero joins. No natural boundary, sound, physical lock, independent digital capture or other-player handoff was verified. The app reported 220148 native queued frames with a 176400-frame ring because pending transfers count too. Split those readouts and clarified the Core Audio switch label. Added scoped handling for Space consumed by the focused playlist and verified it with the simulated Mac window. These final presentation and keyboard edits left the release helper byte-identical (SHA-256 `5ea4864271d54122ddd68677a8da57acf4356d29ad90070bf30196eb029a0a1e`). The Mac locked before a repeat of the outside-repository GUI launch after those edits. The final standalone copy passed strict signing, system linkage, resources and idle helper lifecycle tests.

### Phase 4.5 · Acceptance candidate and handoff

Milestones on the local macos-gui checkpoint branch are `03af694` (listening window), `a2d47e0` (inspector), `67d2c16` (macOS integration) and `991a5f6` (standalone package and RU7 follow-up). The main checkout's Git metadata remains at its older reference. Use `target/session1-checkpoint` and the verified `local-checkpoints/macos-gui.bundle` for the complete history. No publication or acceptance tag.

**Automated** — Release build, formatting, Clippy with the existing SACD exception, 177 Rust unit tests and four integration tests passed. Coverage includes per-channel continuity and DoP markers, CLI errors and TUI tests. The release CLI help smoke check, Swift suite, strict code signing and standalone script passed. The baseline `target/release/dsd-rust` remains SHA-256 `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`.

**Pending** — [Owner acceptance](TESTING.md#phase-4-acceptance) includes sustained listening, transitions, FLAC hardware output, unplug and handback, media routing with other apps, actual Finder Open With, Dock actions, system sleep and visual review at small sizes. No new interactive TUI listening test was performed. The app is locally signed only. Create the acceptance checkpoint after sign-off. Phase 5 has not started. Its review should account for the additive IPC data and snapshot fields documented in [architecture](ARCHITECTURE.md) and the [signal path reference](SIGNAL_PATH.md).

### Phase 4 follow-up · Album playback indicator · December 15, 2026

The current album heading shows a rust speaker and subtle highlight even when collapsed. Pause changes the glyph. Stop clears it. Match the current queue occurrence first. For copied queue entries, use file and source track number only when exactly one visible album section matches. An ambiguous copy leaves the marker off. Browsing selection and album titles do not determine playback.

An isolated macOS window with simulated playback verified the expanded, collapsed, paused and stopped heading states. Swift checks included identical titles, duplicate tracks, copied entries, ambiguous sections and distinct cue movements. The staged release build, final Swift suite, signature and standalone tests passed. Only the signed frontend executable changed in the main bundle. Its Rust helper and the baseline CLI retained their previous hashes. Relaunch after listening to load the new UI.

The listener's 22:32:42 JST report recorded native stereo DSD256 DSF on the Cayin RU7 at 352800 Hz. Output scheduling returned kIOReturnIsoTooOld before any recorded completion, with 176400 frames queued and zero underrun frames. The post-failure frame numbers were 14 frames apart with the planned frame ahead. The report cannot establish the underlying timing cause. The 128 ms steady-state scheduling window had not been established. Subsequent live snapshots showed the same helper advancing on native DSD256. No changes to USB scheduling or new physical playback tests in this increment.

### Phase 4 · GitHub checkpoint · December 15, 2026

The owner approved the current build through the album indicator in `0eefa74` for publication on `macos-gui`. This checkpoint records that decision without changing playback or claiming additional manual tests. The Phase 5 audit has not started.

Pre-push checks passed for 177 Rust unit tests, four integration tests, formatting, Clippy with the documented SACD exception, the Swift regression suite, strict code signing and the standalone helper check. The baseline CLI checksum was unchanged.

For the isolated native DSD256 startup failure above, system logs showed Pine Player Pro exiting normally about 60 seconds before the USB controller error. A causal connection remains unproven. Leave the scheduling window unchanged and compare startup timing if the failure recurs.

## Phase 5 · Final software quality review · December 16, 2026

[Final quality review](FINAL_QUALITY_REVIEW.md) is ready for owner approval. The review used a fresh local clone of the approved Phase 4 bundle at `181bb78`. Only documentation changed. The accepted checkpoint, original bundle, app, CLI, user data and visual design remain intact. USB acquisition was excluded. No changes were published.

Debug and optimized Rust each passed 177 unit and four integration tests. Formatting, all-target check, Clippy with the documented exception, release build, Swift checks, strict signing, standalone copy and CLI smoke passed. Strict Clippy still flags the DST table loop. Additional in-memory checks passed 2,049 mixed DSD joins, raw SACD channel and seek checks on the control image and five PCM output layouts. Damaged DST, DSF and FLAC inputs produced incorrect payloads. A scripted queue rejection reproduced a wrong-track start. See the review for boundary cases, measurements, regression risks and proposed order of work.

Three isolated model and signed-helper launch and Quit cycles passed. The separate window fixture aborted during macOS application registration before player startup. Desktop integration and physical playback remain unverified in this session. No DAC was used. Hold final sign-off and wait for owner approval before remediation. The documentation checkpoint is on `macos-gui` in `target/final-qa`, with a separate local bundle at `local-checkpoints/final-quality-review.bundle`.

## Phase 5 · Approved first pass · December 16, 2026

After the review at \`ca85990\`, the owner approved A1–A3 and R1. Regression tests reproduced short DST acceptance, DSF reads beyond audio, FLAC frame conflicts and a stale queue link. The candidate now rejects the affected blocks before payload delivery and reconciles queue occurrence IDs, paths and track numbers before playback. A saved playlist edit survives helper rejection. The old queue and bookmark remain independent until an explicit successful replacement.

[First-pass verification](FINAL_QUALITY_REVIEW.md#first-pass-verification) records the evidence and limitations. Debug and release each passed 186 unit and four integration tests. The documented lint configuration, formatting, all-target check, release build, Swift suite, CLI smoke, signature and standalone checks passed. Strict Clippy still flags the existing DST tap loop. Three idle startup and shutdown cycles passed using temporary state. No desktop window or physical playback was tested.

The candidate and local Git checkpoint are in \`target/final-qa\` on \`macos-gui\`. The new recovery bundle is \`local-checkpoints/phase5-pass1.bundle\`. Source and tests are mirrored in the primary checkout. The original Phase 4 archive, accepted app binaries, baseline CLI and Cargo.lock retain their review hashes. USB acquisition, playlists, preferences, design and system settings were untouched. Nothing was published. Keep final acceptance open. Further remediation requires separate approval.

## DC-Elite output label · December 21, 2026

The connected device's USB product is iBasso DC-Elite (2fc6:f0b5). Its audio streaming interface calls itself “Primary Play Interface”. The Swift output picker, selected output summary, live summary and signal path now display “iBasso DC-Elite” for that interface only when the Apple USB audio UID identifies the exact manufacturer and model. Other devices and custom labels retain their names. The UID used by START and persistence, raw diagnostics, Rust engine, transport selection, USB acquisition and macOS settings are unchanged.

The owner reports the RU7 works. Four DC-Elite failures on December 20–21 occurred during opening on two stereo DSF recordings labeled DSD256. The helper reported “the audio device is busy reconfiguring”. This error comes from Core Audio AudioDeviceStart returning status 35 at the retry deadline. For DSD256 the Core Audio path uses a 705,600 Hz DoP carrier. The reports do not establish the cause of the refusal. The DAC was attached via a USB hub during inspection. Its connection during the earlier failures is unknown.

Debug Rust passed 186 unit and four integration tests. Swift checks, standalone copy, idle worker round trip and strict signing passed. An isolated helper simulation using the observed UID confirmed the original START target, active device label during a simulated RU7 attachment and raw details. The sandbox returned no live Core Audio outputs. The USB registry, the saved output UID and the player's failure logs provided device identification. No real playback, new USB claim or system change was made. The label change does not resolve the startup failure.

The isolated candidate is based on the first Phase 5 checkpoint at 9e1dcb6. Its working copy is under target/dc-elite. The separate checkpoint is local-checkpoints/dc-elite-label.bundle. The original Phase 4 app, first-pass candidate and baseline CLI remain intact. Nothing was published.

## Local app update · December 21, 2026

The recent-app entry pointed to the original `target/gui-build/Rust in Peace.app`. The separate DC-Elite build had left this copy on Phase 4. After the owner requested an in-place update, the signed bundle contents were replaced with the tested build at `f3b0f8e`, including the approved Phase 5 first pass. The original app directory and bundle identifier were retained. The full Phase 4 bundle is archived in `local-checkpoints/Rust-in-Peace-Phase-4-original.zip`. Its extracted files and signature were verified before replacement.

All installed files matched the candidate. Strict signing, standalone copy, idle helper and Swift checks passed against the updated local copy. The playlist store, preferences and baseline executable retained their previous checksums. No player restart or physical playback was performed. The DC-Elite Core Audio startup issue remains open.

## DC-Elite manual track change investigation · December 21, 2026

The owner reports that initial playback and Stop then Play work on the DC-Elite while a direct double-click during playback can fail. [DC-Elite playback investigation](DC_ELITE_PLAYBACK.md) records the four existing opening errors, the Core Audio status 35 path and an isolated reproduction using stereo DSD256 over simulated 705,600 Hz DoP.

The worker closed and reopened the stream in all 30 timed manual switches. Automatic compatible advancement retained stream 1. A brief injected start refusal recovered. An injected failure that persisted after rapid reacquisition produced the same error through all four setup attempts. The actual DAC's readiness interval and cause remain unmeasured. Compare the physical device's release and start results before changing the retry policy. No installed app, production source, playlist, preference, USB acquisition or hardware changes were made.

## DC-Elite timing follow-up · December 21, 2026

The owner reports normal DSD256 automatic advancement with repeat off and about 30 seconds on Starting after a direct switch. A fifth local failure report confirms the same opening error. [Timing investigation](DC_ELITE_PLAYBACK.md#timing-probe-verification) records two distinct injected delays that both yielded about 29 seconds and the same error. No physical cause has been assigned.

The separate diagnostic app at `target/DC-Elite-Trace.app` retains limited worker and bridge timing information for the next user-initiated playback test. It passed the 190 Rust checks, Swift checks, standalone copy and signature verification. Its separate diagnostic checkpoint is `33ee7b4`. No changes were deployed to the normal player. No system setting or USB code changed. Physical trace pending.

## DC-Elite physical trace · December 21, 2026

The listener completed the timing test using the DC-Elite, stereo DSD256 DSF and Core Audio DoP at 705,600 Hz. [Physical trace and proposed comparison](DC_ELITE_PLAYBACK.md#physical-trace--21-december-2026) documents a successful first start and failed direct switch. Four synchronous AudioDeviceStart calls returned status 35 after 7.349–7.400 seconds each. They occupied 29.498 seconds of the 31.873-second START interval. The preceding stop and callback destruction succeeded. The first exclusive request followed release by 35.330 ms. The observed interval alone does not prove a cause.

The normal app, diagnostic app, USB acquisition and playback configuration are unchanged. A controlled restart comparison and any retry policy change await approval.

## DC-Elite restart trial · December 21, 2026

Following approval, the normal local app at `target/gui-build/Rust in Peace.app` was updated in place. The [restart trial](DC_ELITE_PLAYBACK.md#approved-restart-trial--december-21-2026) waits out the remainder of one second after interrupting exclusive Core Audio on the DC-Elite. A single blocked start that takes at least two seconds and returns 35 now ends setup on that device instead of repeating the stall. Short refusals still retry. No changes to USB acquisition, payload preparation, Swift source, playlists, preferences or system settings.

The isolated stereo DSF DSD256 DoP simulation at 705,600 Hz passed ten manual switches, automatic continuity, queue and paused switches, Stop and Quit cancellation and brief refusal recovery. A seven-second refusal ended after one call. A DSD128 rate transition also passed. Physical acceptance of this build is pending for the DC-Elite. No RU7 hardware test was performed.

Both debug and release passed 189 unit tests and four bridge tests each. Formatting, all-target checking, Clippy with the documented DST allowance, the macOS build, Swift checks, standalone copy and strict signing passed. Repeated the Swift, standalone and signing checks on the installed app. Its helper SHA-256 is `98136689c70398c6685373ec7636f90962a7dbb665b82ee3ccf6f1c69d57aefe`. Verified a complete restore of `local-checkpoints/Rust-in-Peace-before-DC-restart.zip` in a temporary directory against the previous app's files and signature. The baseline CLI hash remains `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`. The Phase 4 checkpoint and separate trace build remain intact.

Local Git checkpoint in the writable `target/dc-elite` checkout on `macos-gui`, exported to `local-checkpoints/dc-elite-restart.bundle`. The primary checkout retains its existing Git history and unrelated changes. No publication.

## DC-Elite native DSD512 investigation · December 21, 2026

The listener confirmed the DC-Elite DSD256 track-switch fix. A separate [native DSD512 investigation](DC_ELITE_PLAYBACK.md#dsd512-native-usb-investigation--december-21-2026) identified a pre-stream USB claim failure. The owner approved a diagnostic investigation. The isolated `target/native-trace` checkout and `local-checkpoints/native-usb-trace.bundle` hold checkpoint `7eac317`. Use `target/Native-USB-Trace.app` for this test. No USB implementation change was applied to the normal project. The original CLI, normal app executables and Phase 4 checkpoint are preserved.

Each diagnostic build profile passed 192 unit and four bridge tests. Formatting, checking, Clippy with the usual exception, Swift checks, standalone copy, signature and idle helper checks passed. Five simulated acquisition outcomes produced the expected private traces. A physical DC-Elite DSD512 trace and optional RU7 DSD256 control remain pending. The fixture results are separate from listener observations.

## DC-Elite exclusive access confirmed · December 21, 2026

The [physical USB trace](DC_ELITE_PLAYBACK.md#physical-native-trace--112053-jst-december-21) for the DC-Elite and stereo DSD512 DSF confirms all four re-enumeration requests succeeded and both audio interfaces refused every open. No native stream started. The 6.213-second claim does not identify the competing client. The observed location corresponds to the hub path. No RU7 hardware result for this run.

Updated only the separate Native-USB-Trace.app to checkpoint 9ef4874, archived as local-checkpoints/native-usb-trace-v2.bundle. It records the steps before the first open without adding IOKit requests or changing the acquisition decisions. Debug and release each passed 193 unit and four bridge tests. Swift, Clippy with documented allowance, formatting, build, standalone, signature and idle checks passed. Five mock cases verified the reports including an injected iterator delay. Normal player and baseline hashes match. Awaiting a direct DC-Elite v2 trace and optional RU7 comparison.

## DC-Elite native DSD512 switch diagnosis · December 21, 2026

The listener confirmed actual DC-Elite playback of stereo DSF DSD512 over native USB. The [v2 comparison](DC_ELITE_PLAYBACK.md#native-dsd512-switching--december-21-11281129-jst) found one successful acquisition and three failed claims, including one in a new helper. The playlist path can relinquish the DAC before the replacement start. Three isolated trials each of playlist double-click, queue double-click, Next and Stop then Play confirmed the ownership difference under an injected second-claim failure. No normal or diagnostic app changed in this investigation. The proposed handoff correction is separate from initial acquisition reliability.

## Native album handoff deployed · December 21, 2026

The everyday Rust in Peace app now loads the replacement album queue and starts it in one request on an existing native worker for the same output. This applies across native DACs including the RU7. No edits to USB acquisition, native streaming, payloads or the Core Audio restart logic. Swift commits the queue on acknowledgement and reinstalls the last confirmed queue after a cancelled handoff. The [DC-Elite investigation](DC_ELITE_PLAYBACK.md#native-handoff-implementation-and-software-verification) separates simulation from physical acceptance.

Debug and release passed 191 unit and four bridge tests each. Formatting, all-target checking, Clippy with the existing DST exception, build, Swift tests, standalone and strict signature checks passed. Swift checks cover a paused later movement, changed output, persistence and cancellation with queue recovery. Five simulated direct switches succeeded with a second claim forbidden. Seven successive switches in one session also kept a single claim. The initial claim can still fail. Physical DC-Elite stereo DSF DSD512 and RU7 native switching on the updated app remain unverified.

Installed at target/gui-build/Rust in Peace.app with the signed helper SHA-256 5302122cf1bbfbeae560221430525ded643747cf9e7b446c05f2d989ca9365a4. Verified a full temporary restore of local-checkpoints/Rust-in-Peace-before-DSD512-handoff.zip against the old app and repeated signature, packaging and Swift checks on the installed copy. Baseline CLI hash and Phase 4 archive verified. Existing playlist files, preferences and diagnostic apps were left alone. Local checkpoint in the writable target/dc-elite checkout and local-checkpoints/dsd512-native-handoff.bundle. No publication.

## DC-Elite first play after relaunch · December 21, 2026

The owner's fresh-launch DSD512 failure at 18:56:16 JST matches the 702-poll report from the deployed normal helper. Earlier file availability errors were separate. The [startup comparison](DC_ELITE_PLAYBACK.md#first-play-after-relaunch--december-21-1856-jst) verified identical first-play commands from both Swift versions against a scripted helper. The native acquisition code is identical. Earlier detailed traces show a redundant second interface enumeration. Its contribution to the failure is unproven. No application, USB or system change was made in this diagnostic pass.

## Universal DAC experiment · December 21, 2026

The owner approved testing a common native acquisition strategy and replacing the previous model-specific workarounds. This isolated macos-gui checkout starts at d5edadf. The test copy is target/Universal-DAC-Test.app in the parent project. Its signed helper SHA-256 is ba5a280b770e62cdce91b0eed66e36c3f466339f93ee1a161ed5e993f51b81b9. The normal app remains on 22ef5cb. The CLI baseline, Phase 4 archive, normal playlist store and diagnostic apps were left untouched. Both players share a bundle ID and store, so quit one before opening the other.

### Changes and limits

- Native USB now tries both descriptor-selected interfaces as they appear in one iterator per poll. A successful half stays open while the other retries. A missing device during polling drops a partial claim. Cancellation and timeout close partial interfaces and request handback. The existing four attempts, deadlines and open methods remain. Errors describe the last observed result per role when available. Exclusive access does not establish which process held an interface.
- The [earlier physical traces](DC_ELITE_PLAYBACK.md#first-play-after-relaunch--december-21-1856-jst) showed a redundant lookup. Removing that lookup saves work, but exclusive access can already be unavailable at the first open. The same-output native queue handoff from 22ef5cb still avoids reacquisition on a direct switch. Stop still gives up ownership.
- After interrupting exclusive Core Audio playback, the same target uses twice the preceding successful start duration as a settling estimate. It checks the reported owner and restored nominal rate before leaving early. Extra waiting ends after one second. This is a heuristic and may add delay or underestimate recovery. Full output validation still runs. A status 35 call that blocks for at least two seconds stops the outer retry cycle for exclusive playback. A single synchronous call can still run longer. Short busy responses retain retries. No wait is added to natural gapless transitions.
- The picker and signal path derive labels for a small set of generic interface names from recognizable USB vendor and product fields. Custom names, unrecognized IDs and stored device identity are preserved. Transport selection, sample packing and audio data are unchanged.

### Software verification

Debug and release each passed 194 unit and four integration tests with locked offline dependencies. Formatting, all-target checking, Clippy with the documented needless_range_loop allowance, ./macos/build.sh, Swift playlist and state checks, standalone packaging and strict signature checks passed. The separate copy matched the built bundle. Its helper negotiated, listed outputs, reported stopped and exited cleanly without playback.

Local simulations under target/review in this checkout used synthetic stereo DSF tracks and substituted device calls. These are additional experiments outside the committed suite.

| Simulation | Result |
| --- | --- |
| Native acquisition functions with mocked IOKit calls | Nine cases passed. Both interface orders, first-control refusal, failed number read, cancellation, detach, iterator failure, persistent exclusive access and partial timeout. |
| Swift player and Rust worker with simulated native USB | Fifteen cases passed, including repeated DSD512 switches on one claim, explicit Stop with an injected second-claim refusal, missing media, Quit and switching to DSD256 DoP. |
| Swift player and Rust worker with simulated DSD256 DoP at 705,600 Hz | Eight cases passed. Two different IDs with 601 ms startup waited about 1,003 and 1,002 ms from release to reclaim. A fast device took about 2 ms. Short refusals recovered. One injected seven-second refusal ended after one blocked call. Automatic advance retained one stream and recorded one join. Stop and Quit cancelled the wait. |

### Hardware acceptance pending

No real audio was played by these checks. Compare repeated fresh first plays and explicit Stop then Play separately from direct double-clicks. Use the DC-Elite with stereo DSD512 DSF over native USB, then DSD256 DSF over DoP. Check the RU7 with DSD256 DSF over native USB. For each, record signal path, successful starts out of attempts, switch results, automatic advance and device release after Stop and Quit. Keep the normal build until physical testing supports adoption. No system configuration changes or GitHub publication.

## Universal DAC test copy · December 21, 2026

The separate target/Universal-DAC-Test.app is from macos-gui checkpoint f0df86e in target/universal-dac, archived in local-checkpoints/universal-dac-test.bundle. See that checkout's docs/DEVELOPMENT_STATUS.md for the implementation, measurements, limits and hardware checklist. The changes cover single-pass native interface acquisition, adaptive exclusive Core Audio restart timing, bounded busy retries and generic USB display names. The normal app and production sources are unchanged. Quit the normal player first because the test build uses the same playlist store and bundle identifier.

Debug and release each passed 194 unit tests and four integration tests. Build, lint with the existing exception, Swift checks, packaging, signing and idle worker checks passed. Nine simulated acquisition cases, fifteen simulated native playback cases and eight simulated DoP cases passed. Physical DC-Elite DSD512 native first starts and switches, DC-Elite DSD256 DoP switches and RU7 DSD256 native regression checks remain pending. Keep the normal app until hardware acceptance.

## Universal test hardware feedback · December 21, 2026

The listener reports working DC-Elite DSD256 DoP. [Five DC-Elite DSD512 failures](DC_ELITE_PLAYBACK.md#universal-test-results--december-21-19141916-jst) on stereo Chopin DSF recordings across two test helpers ended before native streaming. Both interface roles last reported 0xe00002c5, including the screenshot's 649-poll window. The single-pass experiment did not resolve first acquisition. A read-only registry check identified the current hub path and both interfaces without acquiring the DAC. Compare direct USB starts using the same test build. Leave the normal app unchanged pending further evidence. Documentation only, no playback or suite rerun.

## USB interface publication experiment · December 21, 2026

Isolated macos-gui checkout under target/usb-events, based on f0df86e. The standalone test copy is target/USB-Events-Test.app in the parent workspace. Its signed helper SHA-256 is 9a5a3fef306a46f2224e92543a01ca05d0b49cc8704ac4e3893033e4d572a9e4. The owner's DC-Elite DSD256 DoP result and six native DSD512 opening failures through 19:22:54 JST belong to the previous experiment. The last one used helper 24150 and recorded 741 polls in the final window. Failure reports do not supply a success rate.

### Experiment

- On an explicit native playback request, register for first publication of USB host interfaces before each re-enumeration. The callback only drains and rearms the iterator. The worker wakes on a notification or a 500 microsecond timer, and falls back to timed checks if registration fails. Drop the private run-loop source, iterator and port on every exit. Idle startup and DoP do not register the listener.
- Match the selected vendor, product and USB location. Enumerate the selected parent's children directly, check the registry number when available and confirm the plug-in number against the audio descriptors before opening. Retain a successful role and retry the missing one. A changed parent registry ID invalidates any partial claim. Reuse the parent device reference within a generation for handback. If location is unavailable, fail before requesting a reset. Moving ports during an attempt requires a new playback request.
- After 100 ms in an attempt, use the previous USB interface iterator if either role has no open result. Preserve four attempts, the 1.5 s window per attempt, existing open methods, cancellation and handback. No DAC-specific selection, system settings, payload, transport, queue, DoP or UI changes.
- USB-Events-*.log in the existing private log directory records VID, PID, location, DSD rate and descriptor roles without serial numbers, titles or paths. Times are microseconds since the claim began. Each attempt groups observations by role, operation and status, retaining first and last observation times, count and any dropped rows. Subtract reset_return when comparing attempts. A publication_wake is a source wake, potentially from another USB interface. visible is the worker's observation of a numbered node, not the instant the kernel published it. Compare open_begin, open, open_seize, both_open and any fallback or partial handback. Acquisition success does not establish clock lock or playback.
- Failed claims save after cleanup. Successful reports stay in memory until Stop, failure reporting or normal Quit. Use Stop between trials to flush and reacquire. This diagnostic build can accumulate private reports. Keep it separate from the normal app.

### Checks

Debug and release each passed 197 unit and four bridge tests. Locked offline builds, formatting, all-target check, Clippy with the documented DST allowance, ./macos/build.sh, Swift checks, standalone copy, system linkage, plist and strict signature checks passed. The final copy matched the built app and the actual packaged helper negotiated, enumerated outputs, reported stopped and quit without an acquisition trace. Earlier helper and baseline hashes matched. The Phase 4 zip passed its integrity check.

Additional local checks in target/review used substituted hardware calls. Twelve acquisition cases passed, including both orders, partial retries, failed number read, cancellation, registry generation replacement, enumeration failure, persistent exclusive denial, partial timeout, delayed fallback, inconsistent interface number and no listener. Fifteen Swift/worker native playback cases and eight DoP cases passed with synthetic stereo DSFs. A separate diagnostic lifecycle check verified immediate failure reports and deferred writes at Stop, error and Quit with mode 0600. These simulations do not measure the physical outcome.

A read-only probe of the attached DC-Elite used the new parent lookup and child enumeration without opening a device. It rejected a mismatched port and product and observed interface numbers 0, 1 and 2 in 100 of 100 runs. Median 218 microseconds, 95th percentile 256 microseconds. Notification registration, initial drain and teardown also passed. This was an already registered device. Live publication delivery, open timing, actual audio, hardware release and reliability remain unverified.

### Hardware handoff

Quit other copies before using this one because they share preferences, logs and playlists. Keep the existing hub and port for the first comparison. Try the same stereo DSD512 Chopin DSF on the DC-Elite, verify native DSD at 705,600 frames/s, then Stop. A failed first start is sufficient to inspect the trace. Otherwise repeat until ten consecutive independent starts succeed. Test playlist double-click while playing separately, followed by Stop and Quit. Confirm DC-Elite DSD256 DoP at 705,600 Hz and RU7 DSD256 native at 352,800 frames/s, including switching and release. No deployment to the normal app pending physical results.

## USB publication test build · December 21, 2026

A sixth failure report from the previous universal test, 19:22:54 JST (helper 24150), recorded 741 polls in the final window and exclusive denial on both roles for Grande Valse Brillante, DC-Elite native DSD512. The owner approved an isolated event-driven experiment. The new target/USB-Events-Test.app comes from macos-gui checkpoint 098f569 in target/usb-events, backed up in local-checkpoints/usb-events-test.bundle. See that checkout's docs/DEVELOPMENT_STATUS.md for timing definitions, implementation, verification and the hardware checklist.

The test worker listens for first interface publication only during an explicit native claim, checks the USB port and registry generation, scans the selected parent's interfaces directly and retains timed fallback. Private USB-Events-*.log reports are saved to the existing log folder. Quit other copies before testing. Debug and release each passed 197 unit and four bridge tests. Swift, signing, standalone and 35 additional mocked scenarios passed. Read-only device discovery succeeded on the already attached DC-Elite. Actual DC-Elite native DSD512 acquisition and switching, DC-Elite DoP DSD256 and RU7 native DSD256 still require listener testing. Production code, normal app, earlier test copies, baseline and Phase 4 are unchanged.

## USB publication hardware observations · December 21, 2026

The listener reported playback and direct double-click switching with both DACs. The two screenshots show stereo DSF from Shaping Chopin playing as native DSD512 at 705,600 USB frames/s on the DC-Elite and RU7. The USB-Events-Test helper 31545 saved five traces on the same port. Both interfaces opened on attempt one in all five, with no fallback iterator or publication wake recorded. The traces support direct registry enumeration. They cannot establish a benefit from notification delivery or ten consecutive independent starts.

| DAC | Source | Time to acquire | Observations |
| --- | --- | --- | --- |
| DC-Elite | DSD512 | 58.784 and 58.220 ms | Both claims succeeded. |
| Cayin RU7 | DSD512 | 49.202 ms | VID 2d87, PID c002 match the attached RU7. Playback screenshot shows nine seconds of progress. |
| Cayin RU7 | DSD256 | 53.859 and 50.615 ms | At 19:48:02 JST the first claim was followed by an output scheduling failure (0xe00002ee) at zero elapsed frames and zero feeder underruns. A later acquisition succeeded. |

The [RU7 manual](https://cayin.com/ca-inhalte/uploads/2023/11/RU7-Anleitung-DEU.pdf) lists DSD256 as the USB input ceiling. The recorded DSD512 behaviour is outside that specification. The player requires a matching 705,600 Hz clock readback before starting transfers and advances on USB completions. The trace records the requested DSD rate and acquisition status. Internal conversion cannot be inferred. A separate read-only clock-range query found no accessible native devices in the diagnostic context, so the advertised range on this unit remains unconfirmed. Treat DSD512 on RU7 as an observation only. Investigate the separate DSD256 scheduling error before promotion. No application or configuration changes.
