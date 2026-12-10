# Development status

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
