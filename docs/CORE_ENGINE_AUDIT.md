# Rust in Peace · Phase 5 initial engine audit

**16 December 2026 · macos-gui · approval pending**

**Release recommendation — hold.** A truncated compressed SACD frame became a full frame of constant one-bits. An incomplete DSF block drew audio from an ID3 tag. Inconsistent FLAC metadata changed channel count, level and rate without a decoder error. All three reached the software payload. No malformed test audio left memory. Avoid playing suspect media on the accepted build.

The strongest positive evidence is for the normal sequencing and packing path. Stereo channel comparisons passed across 2,049 mixed-container joins and all 192,034 codes of an independently generated 24-bit FLAC. There is no basis here to change the RU7 acquisition timing, replace the engine or claim physical bit-perfect delivery.

| Severity | Count | Interpretation |
| --- | ---: | --- |
| Critical | 4 | Three reproduced payload defects and one credible native interface lifetime race |
| High | 8 | Reader boundaries, memory bounds, output lifetime, cancellation, stale state and routing |
| Medium | 5 | Format guardrails, synchronization, measurements, dependency and packaging risks |
| Low | 1 | Build contract and lint drift |

**Decision requested.** Approve the staged work below, or select finding IDs. Nothing in this report authorizes implementation. The only repository changes at this checkpoint are documentation. No release candidate, tag, publication, remediation or new hardware acceptance.

## Evidence and baseline

All source line numbers refer to **181bb7876f91561b6c50b491f233bfb5dbfe5576**, tree `3f151a2f72c6d825f93d5d5af92811cd57c11b91`. Use `git show 181bb78:src/sequence.rs | nl -ba` in the checkpoint repository to resolve a location. The main working directory's HEAD is older (`b085f07`). Comparing its files to the clean `target/session1-checkpoint` checkout found only untracked Finder metadata. The verified original `local-checkpoints/macos-gui.bundle` contains the full history through 181bb78. The accepted feature commit is `0eefa74`. The isolated build used a fresh clone of that bundle under `target/phase5-audit`.

- Original `1701fd01eddad49dfdc75bb3226f26e2476abf91` was inspected from Git. The adjacent `../dsd-rust-baseline` contains the binary and environment record. Both that file and `target/release/dsd-rust` hash to `f990a4c6583962355a2c55a8a42005ad1aef78f44bfd2e7e598a5fb275da0d4d`. Original environment was arm64 macOS 27.2.1, Swift 6.4.2, Xcode 27.2, Rust 1.100.1.
- History reviewed from upstream through the Swift app and shared worker (`42d53e6`), album, seek and playlist work through `df1ce90`, continuous sequencing and repairs (`e010b3b`, `87e3a6c`, `69c2a03`), device selection, diagnostics and scheduling through `c8e77ee`, then controls, branding, drag, inspector, system integration, packaging and album indicator through approval. The first app checkpoint combines earlier work, so attribution below uses inherited, introduced or mixed where individual phase boundaries cannot be recovered.
- Audit host was arm64 macOS 27.3 (26C62), Xcode 27.3 (27C47), SDK 27.3, Swift 6.4.4 in Swift 5 mode, Rust/Cargo 1.100.1, LLVM 23.1.5. Rust 2024 release uses LTO and one codegen unit. Swift uses `-O` and a macOS 13 target. Mach-O minimums were 13.0 for Swift and 11.0 for Rust. No claim of testing either minimum OS.
- Lockfile SHA-256 was `52cc30ec6b3b24434793e374c0f1f64e718e6f60c684e6547cdfa897718bd929`. The accepted signed helper remained `5ea4864271d54122ddd68677a8da57acf4356d29ad90070bf30196eb029a0a1e`. The isolated signed rebuild was `2c13e65ba197cace2f56ea6c151eb2c0f983a4436f367fafcd83ee6b670bd5f2`. Different toolchains, build locations and signing inputs preclude inferring binary reproducibility from this comparison. No live store, preferences, app or baseline binary was replaced.

### Reproduction

Use a new empty destination for each clone. Run from the project root. Logs and all test stores are disposable. Do not open the rebuilt GUI on the live profile for these checks.

```sh
git bundle verify local-checkpoints/macos-gui.bundle
git clone -b macos-gui local-checkpoints/macos-gui.bundle target/audit-replay
cd target/audit-replay
git rev-parse HEAD
export CARGO_TARGET_DIR=target/gui-build CARGO_NET_OFFLINE=true
export DSD_PLAYER_LOG_DIR="$(mktemp -d)"
cargo fmt --all -- --check
cargo check --all-targets --locked --offline
cargo test --locked --offline
cargo test --release --locked --offline
cargo clippy --locked --offline --all-targets --all-features -- -D warnings
cargo clippy --locked --offline --all-targets --all-features -- -D warnings -A clippy::needless_range_loop
./macos/build.sh
tests/check-playlists.sh
tests/check-standalone.sh
codesign --verify --deep --strict 'target/gui-build/Rust in Peace.app'
target/gui-build/release/dsd-rust --help
target/gui-build/release/dsd-rust info tests/fixtures/stereo-ramp.flac
```

Formatting, all-target check, debug **177 unit + 4 integration**, release **177 + 4**, Swift checks, build, strict signature, external temporary-copy smoke and CLI checks passed. No tests ignored. Normal builds and checks showed no compiler warnings. **Strict Clippy failed** at `src/reader/sacd/dst.rs:379–388` for `needless_range_loop`. The separately documented exception run passed. No suppressions added. CLI identified 64 stereo frames at 44.1 kHz and 16 bits. TUI coverage was automated. The standalone copy verified system linkage, metadata, resources and HELLO, OUTPUTS, stopped STATUS_DETAIL and BYE. It did not launch an interactive window. The helper saw zero outputs here.

### Independent checks

Temporary probes compiled the checkout's reader, audio, DSD, DoP, native and sequence modules by path with Rust 2024, optimization, the locked decoder, and the checkout's Repeat and TrackInfo definitions. They called the software interfaces directly. They did not instantiate HAL or IOKit. The Swift probe compiled the production model and backend with a scripted helper and a separate store. Probe recipes and observed values below are audit evidence, pending promotion to permanent regression tests after approval.

| Check | Input and independent expectation | Observed |
| --- | --- | --- |
| Mixed DSF and DSDIFF | Repeat 1,025 pairs at stereo DSD64. DSF LSB-first, 13 bits, two-byte planar blocks `8b 19 / c2 0a`. DFF MSB-first interleaved `42 96 68 9c`. Reverse each DSF byte on paper, take 13 bits per channel and append the respective DFF channel. | Both 16-bit payload and 32-bit native paths matched 29,725 bits/channel plus terminal 0x69-pattern padding. 7,432 bytes each, final index 2,049. The original hand transcription missed bit 12 on the left. Recomputing directly from fixture bytes corrected the independent reference. No product test or expected result was edited. |
| DoP render | Existing `src/output/stream.rs:967–1125` and `src/sequence.rs:470–559` use channel-specific expected bits, both DSF orders, partial seams, silence and split callback buffers. | Passed including 05/FA phase, extra channels and pause. The longer probe above compares payload before markers. |
| PCM | Independently wrote 96,017 stereo frames at 96 kHz, signed 24-bit verbatim FLAC blocks of 4,096 plus a short tail, with CRC-8/CRC-16. At zero-based i, L = (13007i mod 2²⁴) − 2²³ and R = 2²³ − 1 − (7951i mod 2²⁴). | All codes matched including both extrema. Local afconvert rejected FLAC encoding, so the independent writer supplied the fixture. Existing 16-bit ramps, fixed short final block and CUE joins also passed. |
| Negative cases | Synthetic SACD sectors, invalid container sizes, inconsistent metadata, queue rejection, malformed status and stalled file. | See C1–C3, H1–H3 and H5–H7. No listening or device acquisition. |

## Findings

Confidence concerns the stated evidence. A static risk is a failure path to investigate, even when the inspection is conclusive about the code. No physical effect, crash or hardware damage is inferred from a software result.

### C1 · Critical · high confidence · confirmed · inherited — DST can synthesize a full invalid frame

**Location** — `src/reader/sacd/dst.rs:43–55, 299–333, 338–367, 398–432`, `src/reader/sacd/mod.rs:236–255, 382–397`.

**Evidence and impact** — Exhausted bits read as zero through header parsing and arithmetic decoding. With two channels and 37,632 samples/channel, decoding `fc 00` returned success and **75,264 one-bits**. A one-track synthetic image with one sector beginning `25 90 02 00 00 00 04 fc 00` and a one-frame TOC returned 4,704 payload words of 0xffff and normal EOF through Sequence. The declared sample total therefore cannot detect this failure. A short uncoded `00 12` also succeeds by filling missing data with 0x69. An existing unit test explicitly expects short uncoded padding. Constant DSD is not the idle pattern. Never route these fixtures to a DAC.

**Proposal · high risk** — Require complete structural fields, enforce bounded arithmetic termination per the supported DST profile, and reject incomplete uncoded bodies. Preserve legitimate terminal lookahead. Review the padding test explicitly. Verify truncation at header/table/body boundaries and compare valid compressed frames sample by sample with an independent decoder or trusted reference before shipping. A blanket ban on all decoder lookahead risks rejecting good albums.

### C2 · Critical · high confidence · confirmed · inherited — DSF crosses the audio boundary

**Location** — `src/reader/dsf.rs:92–135, 166–189`, `src/sequence.rs:345–361`.

**Evidence and impact** — Data length limits average bytes per channel. The read still fills an entire planar block from the underlying file. With two channels, MSB-first, block size 4, 16 samples/channel, four data bytes `12 34 ab cd` and an ID3 header at offset 96, the sequencer returned L = 0x1234 and R = **0x4944** (“ID”), then success. A sample-count check alone passes. The baseline already read unbounded blocks. Phase 3's final-bit repair does not close this gap.

**Proposal · moderate risk** — Check file, data, metadata and required channel extents with checked arithmetic. Bound every read to audio. Reject missing channel material before queueing. Verify this case, truncation with and without tags, both byte orders, partial last bytes, legal padding and seek-to-tail. Keep the existing short-block coverage and explicitly reconcile any stricter policy.

### C3 · Critical · high confidence · confirmed · inherited — FLAC frame and STREAMINFO disagreement

**Location** — `src/reader/flac.rs:132–156, 208–215, 302–337`, `src/audio.rs:22–23`, `src/sequence.rs:253–263`, `src/output/encoding.rs:76–95`.

**Evidence and impact** — In separate copies of `tests/fixtures/stereo-ramp.flac`, change only the packed big-endian field at bytes 18–25. Set channel count minus one to 0, depth minus one to 7, rate to 96,000 or total to 32. The stereo frame then lost its right channel, produced −26,214,400 and +32,768,000 as the first two codes, ran through the reader labelled 96 kHz, or returned 64 frames before the length error respectively. Those codes exceed signed 24-bit range. A larger declared channel count can also index outside Claxon's decoded planes. Frame CRCs do not cover these metadata changes.

**Proposal · moderate to high risk** — Validate each block's actual channels, precision, rate, size, remaining length and sample range before widening or emission. Check what Claxon's public block interface exposes. Evaluate a narrow header check if needed. Do not clamp, rescale or silently drop samples. Test all four mutations, extra channels, final short blocks, valid extreme codes and bounded CUE spans. Ensure the first invalid block never reaches either output.

### C4 · Critical · high confidence in race path · plausible memory unsafety · inherited — cross-thread native release

**Location** — `src/main.rs:177–190`, `src/tui/mod.rs:125–136`, `src/output/usb/device.rs:368–421, 566–638`, `src/output/usb/stream.rs:243–307, 375–425, 627–766`.

**Evidence and impact** — The CLI's second interrupt or the TUI's first termination handler can take the global Claim, close interfaces and release COM references while the USB thread still holds copies of those pointers. The mutex serializes taking the global record. The submit, callback and teardown paths do not acquire it. Process exit comes after release and re-enumeration. A concurrent vtable access can therefore outlive its interface. Core Audio restoration can also race a live callback. No forced hardware race was attempted. The Swift helper does not install these CLI/TUI handlers.

**Proposal · high risk** — Give normal and signal shutdown one owner. Signal cancellation, quiesce submissions, drain and join, then release exactly once. Define a bounded emergency exit that never dereferences an interface owned by a running thread. Verify with a fake interface paused during configuration, submission, completion and drain, then supervised RU7 interruption and handback checks.
