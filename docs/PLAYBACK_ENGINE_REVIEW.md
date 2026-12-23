# Rust in Peace · Phase 6.1 playback engine review

23 December 2026 · macOS 0.1.2 · Review only · Source locations refer to `6f436c8` unless marked otherwise.

## Decision for the feature freeze

**Keep the current engine and native USB implementation.** The strongest case for a change is in SACD seeking. A synthetic disc with two complete, independently checkable DST packets decoded correctly from the beginning. Seeking directly to packet two returned end of track. The same packets in separate sectors worked. For a listener who plays SACD images, that is a better reason to act than a speculative buffer or USB adjustment.

| Order | Recommendation | Decision boundary |
| --- | --- | --- |
| 1 | Authorize regression tests for SACD shared-sector seeks, mixed CUE boundaries and inconsistent FLAC seek points. | Narrow reader fixes only after reproducing the defects in permanent tests. Explicit rejection is acceptable for an ambiguous mixed sheet. |
| 2 | Test Stop and Quit behind slow media operations and simulate failed Core Audio cleanup. | Verify command ordering, callback lifetime and release reporting before changing concurrency. |
| 3 | Collect separate evidence for native startup, sustained transfers and refill after pause. | Keep the existing transfer window, claim strategy and buffer sizes. There is no measured basis for tuning them. |
| 4 | Defer lower-impact count, malformed-input, diagnostics and build issues to focused checks. | No broad refactor, new dependency or packaging change. |

P1 means a concrete correctness issue or a consequential reliability risk worth testing next. P2 means targeted hardening. P3 means maintenance or monitoring. Confidence describes the evidence for the behavior. It does not estimate how often the listener will encounter it. No new release-blocking fault was established for normal continuous stereo listening. Physical bit identity and uninterrupted long-duration playback remain unverified.

## Comparison and provenance

| Implementation | Verified revision | Result |
| --- | --- | --- |
| Original fork | `1701fd01eddad49dfdc75bb3226f26e2476abf91` | Original CLI and TUI, including FLAC, SACD, CUE, native USB and device volume. Inspected Git objects and ran reader probes against an archive. |
| [xenide/dsd-rust dev](https://api.github.com/repos/xenide/dsd-rust/branches/dev) | `1701fd01eddad49dfdc75bb3226f26e2476abf91` | GitHub's branch response on the review date gave the identical commit and tree `a88d14412f6bf82d3a4ecbb203fee101a95fe569`. |
| Rust in Peace, local macos-gui | `6f436c8a694b9ef7297a500afcfa3a209713c210`, tree `3372784c0ca91feeb8f04430de0e1fa94f4414d1` | 60 commits beyond the fork. All 92 tracked paths in the latest local bundle matched the primary files. Only Finder metadata was extra among nonignored files. |

The primary checkout's branch pointer is `b085f07`, 58 commits behind the local checkpoint. Reviewing that pointer alone would omit the current engine. The comparison used the files on disk and a clean clone of `local-checkpoints/rust-in-peace.bundle`. The primary checkout, its index and its refs were left alone. The roadmap's “No audit started” entry predates the [initial audit](CORE_ENGINE_AUDIT.md), [final review](FINAL_QUALITY_REVIEW.md) and [subsequent status records](DEVELOPMENT_STATUS.md). The initial audit ends at C4, so its provisional totals are unsuitable for counting open issues.

### Upstream assessment

**Zero post-fork commits on the observed development branch. Nothing to incorporate.** Git transport could not resolve github.com during `ls-remote` or the isolated fetch. The browser retrieved the live GitHub branch API. Both identifiers from the API matched locally available Git objects, so the upstream source comparison is exact for that response. No remote ref was advanced, and no separate second run of the identical source is counted. This conclusion covers dev only.

| Area | Original decisions retained | Changes attributable to Rust in Peace |
| --- | --- | --- |
| Audio representation | `src/audio.rs`, `dsd.rs`, `dop.rs`, `native.rs` and `output/encoding.rs` are unchanged. DSD is chronological MSB-first per channel. Native sends four bytes per channel, earliest first. DoP carries two bytes with alternating 05/FA markers. PCM codes are left-aligned at 24 bits. | `src/sequence.rs:52–165,247–296,344–463` joins source samples across compatible tracks, including inside a DSD byte or word. Only the final incomplete carrier word needs padding. |
| Containers | Original raw DFF deinterleaving, CUE linking, SACD TOC and sector search survive. SACD `mod.rs` and `toc.rs` are byte-identical. DFF with DST and segmented SACD DST remain explicitly unsupported. | Exact DSF sample limits, bounded reads, DST completeness checks, FLAC validation and exact seek trimming. Adjacent PCM CUE windows keep unread decoded samples in `src/reader/span.rs:208–259`. |
| Scheduling and controls | The TUI already had a worker. Original `src/tui/engine.rs:218–273` ended the session per track and could carry a USB claim forward. The ring, reader thread and carrier silence on pause were inherited. | `e010b3b`, `87e3a6c` and `69c2a03` added shared sequencing, output-based occurrence tracking, seek correction and cancellation. `src/engine.rs:273–310,406–483` handles errors, drains and explicit release. Natural joins keep a stream. Manual switches may start a new stream on the same claim. |
| Output | Keep rate selection, descriptor checks, exclusive ownership, feedback, abort and drain. | `7fe49ab` and `c8e77ee` protect consecutive audio scheduling and extend eight 4 ms slots to 32. `ff5ae66`, `22ef5cb`, `f0df86e` and `098f569` address Core Audio restarts, manual native handoff and discovery. Since `098f569`, the only diff under `src/` is in `bridge.rs`. |
| GUI lifetime | The original short-lived command could rely more heavily on process exit. | Swift serializes commands to a persistent helper. Recovery snapshots, bookmarks, queue acknowledgements and device release now have to stay coherent across repeated sessions. The 0.1.1 duration and 0.1.2 album-menu changes did not alter decoding or USB scheduling. |

## Phase 5 disposition

| Prior item | Current conclusion and evidence |
| --- | --- |
| A1 / C1, truncated DST | Fixed for the reported cases in `9e1dcb6`. `src/reader/sacd/dst.rs:297–345,500–557` checks complete uncoded bodies, seed and bounded lookahead. `src/sequence.rs:757–800` refuses a two-byte prefix and a missing terminal byte before exposing the bad frame. Two synthetic coded frames pass direct bit checks. This cannot detect every damaged stream. |
| A2 / C2, metadata in DSF audio | Fixed for the reported cases. `src/reader/dsf.rs:107–149,183–207` bounds reads by physical, declared, data and tag ends and checks the final plane. Both bit orders and omitted final padding are covered. Large allocation sizes remain a separate issue. |
| A3 / C3, FLAC frame conflicts | Fixed for the reported cases. `src/reader/flac.rs:108–147,218–270,514–635` validates precision, rate, channels, length and signed range before publication. A valid prefix survives a rejected following block. This does not validate seek-table identity. |
| R1, rejected linked queue edit | Fixed for the reported path. `macos/Player.swift:630–655,691–708,846–855` invalidates uncertain mappings before sending, then installs acknowledged state. `tests/PlaylistChecks.swift:456–500,786–843` covers failed writes, rejection, duplicate paths, retry and native replacement cancellation. |
| A4–A6, R2–R5, I1, B1 and C4 | Dispositions below. C4 is specific to terminal signal handling. It is outside the GUI helper's normal shutdown path. |

## Reader findings

### 1. SACD seek can skip the requested frame · P1 · High confidence in reproduction

**Inherited.** `src/reader/sacd/mod.rs:281–339,382–410`, `src/sequence.rs:432–462`. The binary search compares only the first start in a sector. If a second frame starts there, the search can advance beyond it. The subsequent forward scan cannot recover an earlier sector. Sequential reads also accept repeated in-range timecodes.

**Evidence and impact.** Built a one-track, two-frame stereo DSD64 image using the miniature TOC in `src/sequence.rs:757–785`, length one sector and duration two frames. The audio sector starts with `49 90 72 91 DA 00 00 00 04 00 00 01 04`, followed by the 114- and 474-byte predictor fixtures in order. On both revisions the linear read matched all 150,528 channel bits. A seek to DoP frame 2,352 landed at 4,704 with zero output. The same packets in two sectors landed at 2,352 with the exact 2,352-frame suffix. Stamps 0,0 also passed sequential length checks. This strengthens A5 with complete compressed packets. It does not establish prevalence on commercial discs. Seeking or restoring a bookmark can skip music even when linear playback is correct.

**Recommendation and benefit.** Start scanning from a provably early candidate, including the preceding relevant sector, and verify that the requested frame is present. Check timecode continuity separately before enforcing it on real discs. This restores seek equivalence without changing DST arithmetic. **Risk is moderate.** Preserve nonzero disc offsets, leading continuation packets and shared track sectors. **Verify** exact suffixes at both frame starts and inside each frame, last sector, duplicate or missing stamps and the next track. Repeat through both 16- and 32-bit sequencing and compare with an independently established linear reference.

### 2. Mixed CUE silently changes the preceding track · P1 · High confidence

**Inherited.** `src/reader/cue.rs:276–365,462–474`. A non-AUDIO declaration returns without changing the active pending track. Its INDEX and potentially its tags still apply to the previous movement. The existing test checks numbering and even expects the end at the next audio track. It never checks the first start or actual codes.

**Evidence and impact.** With `cue-blocks.flac` at 44.1 kHz, use one FILE, tracks AUDIO / MODE1/2352 / AUDIO, INDEX 01 at ticks 0, 1 and 2. Both revisions returned 588 stereo frames for track 1. The first left code was −603,136 (frame 588) instead of −2,560,000 (frame 0), using `(13i − 10000) × 256`. Replacing the middle mode with AUDIO restored the correct opening. The duration alone masks the shifted interval.

**Recommendation and benefit.** Reject ambiguous mixed sheets explicitly during import and direct open unless data boundaries are unambiguous. That prevents playback of a mislabeled interval without expanding format support. **Risk is low to moderate.** Blanket rejection may exclude usable separate-file audio. **Verify** first and last codes, data first/middle/last, INDEX 00/01, FILE changes, intervening titles and ordinary gapless audio-only sheets. Replace the misleading end assertion with the agreed policy.

### 3. An incorrect FLAC seek point can emit shifted samples · P1 · High confidence on inconsistent metadata

**Inherited seek-table trust, modified landing semantics.** `src/reader/flac.rs:233–250,284–297,330–355,453–468`, `src/sequence.rs:247–294`. Exact trimming fixed the original short-tail behavior but still uses the table's sample number as the origin.

**Evidence and impact.** In `stereo-ramp-seek.flac`, the original reader reported 64 and returned no suffix for a seek to 75. Current code returns the correct 21 frames beginning at 147,200. Change only zero-based byte 53 from 64 to 63. Current code reports 75, emits 20 frames beginning at 150,528 (frame 76), then reports unexpected EOF on the next read. The late error cannot retract those codes. The valid control passes. This concerns damaged or inconsistent indexing.

**Recommendation and benefit.** Verify the selected frame identity before exposing samples or fall back to a trusted earlier decode position. **Risk is moderate.** Fixed-block final frames can be short, so using the decoder's block time alone would regress the control. **Verify** both off-by-one directions, wrong offsets, absent tables, variable blocks, fixed short tails and bounded CUE spans against known PCM codes. Require an exact suffix or failure before incorrect output.

### 4. Partial DSD counts and incomplete DFF groups · P2 · High confidence

**Inherited floor division, partially corrected in the fork.** `src/reader/mod.rs:172–190`, `src/reader/dff.rs:92–107,235–257`, `src/sequence.rs:52–74,387–427`, `src/player.rs:462–486`, `src/bridge.rs:153–162`.

**Evidence and impact.** For 17 and 33 bits/channel the current source reports 1 and 2 DoP frames. The segment and read correctly produce 2 and 3. A 17-bit MEDIA_INFO duration correctly equals 17 / 2,822,400 seconds. The residual discrepancy affects the last resumable DoP word, with no demonstrated normal join loss. Stereo DFF bodies `42 96 68 9c` and the same bytes plus `a3` both return one frame and clean EOF. The extra declared audio byte is silently discarded.

**Recommendation and benefit.** Keep exact sample duration distinct from rounded terminal carrier capacity. Reject incomplete interleaved DFF groups. **Risk is low to moderate.** Preserve external chunk alignment and avoid per-track padding. **Verify** 1, 7, 8, 9, 15–17 and 31–33 bits, both bit orders, last-word resume, mono odd lengths, stereo truncation, and cross-file seams under both widths.

## Worker and output findings

### 5. Slow media work can delay Stop and Quit · P1 · High confidence for the bridge, medium for active seek

**GUI serialization added by the fork, inherited reader lock.** `macos/Backend.swift:65–135`, `src/bridge.rs:224–303,437–460,550–555`, `src/player.rs:51–98,656–697,1123–1154`, `src/output/usb/session.rs:330–369,485–516`.

**Evidence and impact.** With a disposable log directory and the copied 0.1.2 helper idle, HELLO succeeded. A temporary FIFO held ARTWORK inside a read. STOP and QUIT had no reply for 1.504 s. Releasing the writer produced ARTWORK, stopped STATUS and BYE in order. This models stalled storage. It establishes serialization, not a measured delay on an ordinary album or a hardware hang. Starting a source and waiting for prefill are cancellable. The 200 ms feeder join limit does not bound a queued command or a seek waiting on a reader mutex. A stalled OS read can also outlive the session with its own buffers.

**Recommendation and benefit.** First test delayed metadata, seek and shutdown with a deliberately slow reader. Discard obsolete requests before dispatch and keep unsupported file types out of the read path. If stalls occur with real files, separate cancellable file work from transport dispatch while retaining FIFO replies. **Risk is high for protocol changes.** A discarded reply can become the answer to the next command. **Verify** bounded action times, late replies, paused seek, active Stop, Quit and repeated cancelled opens. Require exactly one release, no stale start and return to baseline resource counts once the read is unblocked. Avoid routine forced termination.

### 6. Core Audio cleanup can fail without reaching the inspector · P1 · High confidence in the reporting gap, conditional lifetime risk

**Inherited cleanup with later diagnostics.** `src/output/stream.rs:457–463,533–569,591–643`, `src/player.rs:700–708`, `macos/SignalPath.swift:163–171`. Stop failure is logged, callback destruction status is ignored on rebind and drop, and context storage is freed. Some restoration failures only reach tracing. Session finish returns the reader result. Swift may report no release error even when Rust logged one. A late callback would matter if deregistration failed and callback access continued. No such callback or crash was observed.

**Recommendation and benefit.** Inject failed stop, destroy, rebind and restore results before changing ownership. Preserve the original playback error and report known cleanup failures through the existing shutdown result. Establish when callbacks are quiescent before freeing context. **Risk is high.** Premature free or double cleanup is worse than a missing warning. **Verify** one owner, no callback after free, failed-start rollback, no redundant release and accurate stopped/error state. Then verify Core Audio DoP and PCM handback separately. Leave native acquisition alone.

### 7. Resume starvation and USB transfer failures need separate evidence · P1 investigation · High confidence in observations, low in cause

**Inherited pause semantics, fork scheduling and diagnostics.** `src/output/usb/stream.rs:24–36,133–180,196–240,312–338,688–721`, `src/output/usb/session.rs:251–267,317–324,389–417`, `src/diagnostics.rs:285–339`. The following are historical local reports from 21 December JST. The reviewed revision retains the same engine source as the promoted USB Events checkpoint.

| Observation | What it establishes |
| --- | --- |
| DC-Elite, stereo DSF native DSD512, 705,600 Hz, 21:05:30, helper 39129 | First report at 158.944 s in the track showed 3,157 underrun frames (4.47 ms). The earlier review inferred roughly 85 s of pause from system activity times. The snapshot showed 87,164 queued frames, which can include submitted audio. It is not a measurement of ring occupancy at the instant of shortage. |
| Same helper, 21:11:11 | A later snapshot showed 333,394 cumulative frames (472.5 ms) and a separate short output microframe, **0 of 704 bytes**. The last recorded queue count was 443,121 versus 352,800 ring capacity, consistent with in-flight transfers. This is a real transfer error. It does not date every underrun or identify their cause. |
| RU7, stereo DSF native DSD256, 352,800 Hz, 19:48:02, helper 31545 | A successful claim in 53.859 ms was followed by `0xe00002ee` during output scheduling, zero elapsed frames, 176,400 queued, zero feeder underruns. A later claim succeeded. The timing snapshot was taken after the rejection. A longer steady-state window cannot by itself establish first-submission readiness. |

**Current offline check.** Used the unchanged `Engine::fill` body, actual PlaybackState and rtrb ring with a minimal in-memory owner. At each native rate, 680,000 nominal microframe calls (85 simulated seconds) held a full 500 ms stereo ring, produced only 0x69 and counted zero underruns. After resume, withholding all refill delivered the first 500 ms byte-for-byte, then exactly 176,400 or 352,800 missing frames in the next 500 ms. This excludes automatic ring depletion by this paused fill path. It does not simulate thread wakeup, disk latency, actual USB feedback or a partly filled ring.

**Recommendation and benefit.** Keep existing failure handling. Compare the same passage from internal and external storage, no pause versus 5, 85 and 300 seconds. Record stream ID, pre/post queue and counter deltas, timestamps, first successful completion and any packet status. If repeatable, measure producer read and scheduling gaps outside the callback. **Risk is low for measurement, high for transport changes.** Preserve exact packet lengths, no replay of uncertain audio, Stop on failed transfers and explicit retry. Require no counter increase in uninterrupted controls and distinguish a missed deadline from a reader shortage. Never attribute these observations to the hub, disk or pause duration alone.

### 8. Initial acquisition and manual switching · Monitor · High confidence in history, limited current failure-rate evidence

**Fork changes over inherited discovery and restart.** `src/player.rs:148–159,220–244,588–620,945–970`, `src/output/usb/device.rs:197–267,320–407,952–1005`, `src/output/usb/events.rs`, `src/bridge.rs:330–348`, `macos/Player.swift:657–708`.

The [DC-Elite investigation](DC_ELITE_PLAYBACK.md) separates four long Core Audio status-35 calls on a DSD256 DoP switch from native DSD512 exclusive-access refusals before streaming. The current general policy bounds restart settling and avoids repeating a full blocked exclusive start. A single OS call can still block. START_QUEUE preserves the held native DAC on a same-output manual replacement. It cannot help a cold start. Direct registry lookup, publication wakeups and bounded fallback superseded the failed single-pass build.

All 12 retained USB-Events trace files inspected reported acquisition, including six DC-Elite DSD512, three RU7 DSD256 and three RU7 DSD512 observations. These are saved claims, **not** a denominator of independent starts or proof of stable output. Successful traces may flush later and pending history is capped. The four newer 0.1.1 opening reports on 22 December named MacBook Pro Speakers or Fostex PM0.3BD and no native alternate setting. They do not establish a recurrence on either target DAC. No new 0.1.2 hardware run was performed.

**Recommendation and benefit.** Keep acquisition and restart behavior intact. Count cold starts, Stop → Play, direct switches and natural advances separately to isolate failures without destabilizing working hardware. **Risk of changing timing is high.** **Verify** ten explicit starts per target configuration, direct switches both directions, paused switch, cancel during start, disconnect, reconnect and release to another player. Count first successful audio completion separately from claim success. Do not promote the RU7 DSD512 observation to a support requirement.

### 9. Reader allocation and persistent resource lifetime · P2 · High confidence in paths, unknown practical incidence

**Inherited reader sizes and native drain fallback, fork cancellation and traces.** `src/reader/dsf.rs:100–149`, `src/reader/mod.rs:145–149`, `src/reader/dff.rs:48–54,130–165`, `src/reader/sacd/mod.rs:221–255`, `src/output/usb/stream.rs:722–765`, `src/diagnostics.rs:72–89,167–204`.

DSF block size drives scratch and per-channel allocations before block validity is established. DFF PROP/DIIN allocate the declared body before reading it. A zero DST packet count decreases below zero and may accumulate continuations until reset. A timed-out USB drain intentionally retains the engine and buffers for late callbacks, potentially including the ring. The 30-report cleanup covers DSD logs only. USB event files have separate, unbounded on-disk retention. No exhaustion, repeated drain timeout or steady leak was observed.

**Recommendation and benefit.** Validate impossible sizes and packet counts before allocation with checked arithmetic and format-aware bounds. Measure repeated failures and trace growth before deciding on retention limits. **Risk is moderate for rejection, high for early deallocation.** Preserve legitimate omitted padding and large metadata. Never free memory still reachable by IOKit. **Verify** tiny files declaring large bodies without allocating those bodies, valid multichannel controls, zero-packet continuation, repeated simulated disconnects and delayed readers. Track RSS, descriptors, threads and trace bytes through recovery.

### 10. Import and status validation · P2 · High confidence in import behavior, defensive concern for invalid replies

**Fork-specific.** `src/bridge.rs:224–264,461–535,558–595`, `macos/Player.swift:27–48,846–884`, `macos/SignalPath.swift:13–23,68–80`. The copied helper accepted a seven-byte invalid DSF through IMPORT_MEDIA as a named row with empty media fields. DETAILS_MEDIA rejected it. Silent import fallback conflates missing tags and unreadable audio. Swift checks numeric parsing but accepts unknown non-stopped states as active. Duplicate diagnostic keys overwrite one another, and the native access label follows the carrier. The previous malformed-reply injection remains applicable by inspection. No invalid status from the matched helper was observed.

**Recommendation and benefit.** Distinguish unreadable entries from valid untagged recordings. Validate finite, nonnegative times, supported states and active occurrence bounds before publishing. Reject contradictory optional details independently. **Risk is moderate.** Preserve valid entries, stopped zero fields, bookmarks and old stores. **Verify** mixed valid/invalid imports, valid tagless fixtures, duplicates, NaN, malformed details, stale replies, simultaneous warnings and queue replacement. Keep the matched 12-field status and 20-field media record under cross-language tests.

### 11. Terminal interrupt handling · P2 for the project, outside GUI playback · Medium confidence in the race

**Inherited C4.** `src/main.rs:158,181–190`, `src/tui/mod.rs:130–136`, `src/output/usb/device.rs:628–700`, `src/output/usb/stream.rs:243–310,589–599`. A second CLI interrupt or TUI termination can release global interface references while the engine still uses copied pointers. Taking the release record once does not synchronize all uses. The GUI bridge does not install these handlers. No physical race was attempted.

**Recommendation and benefit.** Leave the GUI connection path unchanged. If terminal shutdown is separately maintained, route cancellation to the owner, then join and release once. **Risk is high.** Verify with a fake interface suspended at submission, completion and drain, including a repeated interrupt. Do not exercise forced races on a live DAC.

### 12. Build checks differ from CI · P3 · High confidence

**Inherited policy and tap loop, fork-specific test scope.** `.github/workflows/ci.yml:1–42`, `Cargo.toml:1–6`, `src/reader/sacd/dst.rs:389–398`. Strict Clippy fails on the tap-table range loop. CI runs strict Clippy and Rust tests on dev pushes and pull requests. The documented local command permits that lint. Rust 1.85 compatibility remains unverified with the fork's let chains.

**Recommendation and benefit.** Align the checks in a future build-maintenance pass and test the stated minimum separately. **Risk is low for checks.** Retain a strict lane. Avoid changing a tested decoder solely for lint. **Verify** both Rust profiles, Swift and standalone checks on the intended branch and rerun the bit references after any tap-table change.

## Coverage, efficiency and verification record

### How much confidence the tests buy

| Path | Independent evidence | What remains worth testing |
| --- | --- | --- |
| DSD, bit order and seams | The sequence tests build chronological expectations before writing poisoned DSF tails. This review independently extracted LSB-first DSF bits and MSB-first DFF bits by channel. Both packing widths matched 237,597 bits/channel plus terminal padding across 16,385 joins each. | Add a maintained mixed-container reference, then drive the actual callback and transfer buffers with varying chunk sizes. Compare raw bytes and fixed marker values independently of the production packing helpers. |
| DST and SACD | The two independently encoded predictor fixtures use a direct bit formula. For one-based n the expected bit is the parity of n minus floor(n / period). Left/right periods are 1,009/2,017 and 137/331. The earlier FFmpeg comparison was historical. The direct bit checks ran here. | Add legally available real compressed excerpts with varied filters, probabilities and channel maps, independently decoded reference bytes and complete disc seek cases. Include raw DSD across sectors. Primitive tests alone cannot certify arithmetic termination. |
| PCM and channels | Ramp formulas, signed extrema and CRC-valid left/side fixtures are stronger than encoder/decoder round trips. The prior 96,017-frame 24-bit reference and five output layouts were separate Phase 5 probes. | Retain predictive and mid/side references and asymmetric multichannel sentinels. DFF reads channel count and preserves serialized order. DSF normalizes stored bits. Neither proves physical speaker routing. Verify order and extra-channel silence without remapping. |
| Worker and Swift | Real bridge error, EOF and temporary-store checks complement scripted Swift acknowledgements. The 10,000 idle replies in this review stayed stopped. Existing cancellation and simulated scheduling checks are useful. | A scripted success does not exercise a device. Add failure injection around first completion, release, late replies, EOF after a valid prefix, paused edits and rapid commands crossing a natural join. Check actual occurrence and first emitted sample, beyond command strings. |

**Reproducing the extra join check.** Alternate 8,193 pairs of stereo DSD64 tracks. Use 13 declared DSF bits per channel, LSB-first bytes `8b 19` and `c2 0a`, then four raw DFF bytes `42 96 68 9c` in channel order. Append 13 + 16 chronological bits per pair. Pad only the very last word with the remaining bits of the 0x69 pattern. Expect 59,400 payload bytes per run. The 16-bit check precedes DoP markers. Marker continuity is covered separately by the Core Audio callback tests in `src/output/stream.rs:1060–1179`. The 32-bit check uses native packing. This stresses boundaries, not elapsed playback time.

**Buffer and energy assessment.** `src/bridge.rs:398–404` requests 500 ms. Core Audio sizes for at least four chunks and normally prefills half the ring. Native uses at least 136 ms of prefill or half a ring, whichever is greater, with short-source EOF handling. Nominal stereo DSD512 ring storage is 352,800 × 8 bytes, about 2.69 MiB. USB transfers are additional. Native progress counts successful completions, Core Audio counts rendered frames. Neither measures analog time. Intentional pause retains carrier traffic. The feeder can wake every 2 ms on a full ring and every 5 ms at EOF. These are potential wakeups, not a battery measurement.

Phase 5 measured approximately 0.420 CPU seconds per 19.2 million cached FLAC frames after validation. Large embedded art had a more visible measured cost, with a 4 MiB picture producing an approximately 8 MiB reply. Neither observation justifies changing the audio path. This review did not measure live CPU, energy or memory growth. Profile the helper and GUI separately during active, paused and stopped periods before proposing an optimization. Preserve the no-disk-work callback design.

**Long-duration acceptance still needed.** Run an uninterrupted two-hour compatible queue per path, followed by a separate control and fault run. Use RU7 native DSD256 at 352,800 Hz, DC-Elite native DSD512 at 705,600 Hz and DC-Elite DoP256 at 705,600 Hz. Include a source-rate PCM control. Record elapsed time, stream ID, expected joins, counter deltas, errors, RSS, thread and descriptor counts every 15 minutes. Require no unexpected reopen, underrun or packet errors, and no sustained resource growth after warm-up. Exercise display sleep/wake, extended pause, seek, repeat, mixed-rate relock, Stop and Quit separately. Confirm release to another player and silent relaunch. Report panel indication, listening and host counters separately. Only a suitable independent digital capture can extend byte comparisons to the physical output.

### Commands run and results

Apple silicon, macOS 27.3.1 (26C91), Rust 1.100.1. The following ran in the isolated current checkout with `CARGO_TARGET_DIR=target/gui-build` and Cargo offline. Swift and standalone tests used a copy of the existing signed local 0.1.2 app. No app rebuild or installation.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed |
| `cargo test --locked --offline` | 198 unit + 4 integration passed, zero failed or ignored |
| `cargo test --locked --offline --release` | Same 202 tests passed, zero failed or ignored |
| `cargo clippy --locked --offline --all-targets --all-features -- -D warnings -A clippy::needless_range_loop` | Passed with the existing allowance |
| Same Clippy command without the allowance | Failed on the single lint in finding 12 |
| `tests/check-playlists.sh` | Passed Swift playlist, artwork, playback-state and crash log checks |
| `tests/check-standalone.sh` | Passed copy, resources, strict signing, linkage and idle worker round trip |
| Original `1701fd0` archive, locked offline Cargo tests | Blocked before compilation by uncached `fastrand 2.5.0`. No dependency substitutions. Original reader probes ran separately. |

Additional disposable harnesses compiled the original reader modules directly and the current readers through Sequence, using the existing compiled libraries. The current harness supplied the production Repeat policy and TrackInfo definition. The pause harness isolated the fill routine. These checks, the idle-helper probes and the historical physical logs are separate from the 202 tests. No fabricated or damaged audio was routed to a device.

### Components to preserve

- Leave native acquisition, USB interface matching, clock selection, event wakeups, held-claim reuse, packet checks, feedback, 128 ms schedule and safe drain fallback unchanged.
- Retain the shared persistent worker, explicit acquisition only on playback, occurrence IDs, read-ahead invalidation, natural gapless stream continuity and compatible CUE decoder reuse.
- Preserve both packers, DoP marker ownership, original PCM precision, no DSP or resampling, and existing unsupported-format errors. A changed transport or rate may require a relock.
- Keep the accepted app, signed helper, all three local DMGs, playlists, preferences and the verified CLI. Before and after the review, SHA-256 matched for the app executable, helper, all three disk images and CLI. The baseline CLI and the independent baseline copy both hash to `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d` (SHA-256).

**Proposed next scope.** Start with the three reader regressions. Treat hardware investigation and lifetime tests as separate work. No implementation, merge, rebase, release, push or publication is part of this review.
