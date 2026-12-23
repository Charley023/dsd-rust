# Reading the signal path

Click the transport summary or press **⌘I**. It expands above the scrubber, with a scrollable path and a separate **Engineering diagnostics** disclosure. The last panel visibility is saved. Advanced readings start collapsed. Help → Copy Playback Diagnostics remains available.

## Evidence and scope

The helper owns transport decisions. The summary uses its published state, source format, actual carrier, rate and output name. Idle and stopped summaries instead identify the selected preference. A newly attached output can be the next preference while another device is still playing. “Starting…” includes source preparation, acquisition and prefill. A seek is labelled while its command is outstanding. A very fast command can complete between redraws. Paused retains the stream. Playback failure, disconnection and Stop remove live readings. A failure can leave release unconfirmed. A clean Stop reports the engine's result, with no independent check of the operating system's driver handback.

While open, the normal active/paused 250 ms status poll asks for `STATUS_DETAIL` instead of `STATUS`. One helper snapshot supplies the twelve legacy fields and a `DIAGNOSTICS 1` key/value suffix. No new timer, synchronous UI read, media reread, DAC probe or audio callback work is involved. Operations invalidate older poll replies. A normal command reply has no extended fields. They can briefly show as unavailable until the next poll. The UI checks version, state, occurrence index, carrier, device and rate before accepting detailed values. The app validates the active queue occurrence, finite times and supported carrier before showing a live reading. A duplicate key, older stream ID or contradictory optional measurement discards the detail section while preserving a valid core status and warnings. Exclusive USB access requires confirmation in the detail fields. Missing values carry no numeric meaning. A short-lived event can occur between snapshots.

### Dismissing a buffer underrun

Click **×** beside the orange warning in Now Playing to hide the current total. It stays hidden through pause, resume and compatible track changes on that stream. Additional underrun frames or a new stream can show a warning again. Dismissal leaves volume warnings, error messages, the inspector and logs intact. To estimate total silence in seconds, divide the underrun frame count by the carrier rate in Hz.

## Five stages

1. **Source recording.** The worker's current segment supplies `source_container`, `source_encoding`, `source_bits`, `source_hz`, `channels` and duration. A CUE label comes from the current queue occurrence. The associated file determines the container. DSF and supported DSDIFF contain raw DSD. SACD carries raw DSD or lossless DST, and the worker does not expose each sector's compression flag. FLAC decompresses losslessly to PCM.
2. **Rust playback engine.** Descriptions come from the implemented reader, sequence and packing paths. DSD bit order is normalized when necessary. Channels are interleaved in source order. The player does no sample-rate conversion, DSD/PCM conversion, DSP, volume scaling or downmix. Extra output channels can carry silence. These statements about player processing do not measure downstream behavior.
3. **Transport encoding.** `carrier`, `carrier_hz`, `carrier_bits`, `storage_bits`, `output_channels` and `encoding` describe the open transport. Native USB sends 32 DSD bits per channel per word, earliest byte first. DoP puts 16 DSD bits and an alternating 05/FA marker into 24 bits. PCM source codes are left-aligned in 24-bit engine words. Carrier bits describe the significant word including DoP markers, or the source precision for PCM. Storage describes the USB subslot or negotiated Core Audio callback sample, which may be wider. The callback representation can be integer or float32. Source and carrier rates are reported independently.
4. **Output interface.** Native mode owns the USB interfaces directly. Core Audio reports exclusive access separately from the device mixing switch. A false `mixing_disabled` means the helper did not confirm that switch was off. It cannot establish that mixing occurred. No active mode is inferred from file type or device capabilities.
5. **Hardware destination.** The stream's device name identifies the output. `requested_uid` is the Core Audio UID requested at Start. Native `usb_id` is the vendor/product pair, not a unique serial number. The path ends at the interface. Neither the DAC's internals, lock, analogue output nor sound is measured.

## Diagnostics

| Readout | Meaning and reset |
| --- | --- |
| `stream_id` | Process-local identifier assigned on stream construction. Stable through compatible joins, pause and in-stream seeks. A new ID means another stream opened. IDs may skip and restart after helper relaunch. A new stream can reuse the same native claim. |
| `queue_index`, `track_frames` | Zero-based queue occurrence and track-relative carrier position. Changes on a seek, repeat or track change. |
| `continuous_transitions` | Compatible segment boundaries passed by the output cursor on this stream. Includes continuous repeats. A carrier or rate change with a new stream indicates reconfiguration. A changed ID alone gives no reason for reopening. |
| `underrun_frames` | Missing carrier frames filled with silence during this stream. Counts frames, not incidents. Both this and joins start at zero with each new stream. |
| `queued_frames`, `queue_frames` | Current written minus played frames, and ring capacity. Native queued audio includes USB transfers in flight and can exceed ring capacity. These are snapshots, not percentages. |
| `buffer_frames` | Core Audio device buffer if known. Native diagnostic copy gives a nominal per-transfer size, distinct from the ring and USB scheduling headroom. |
| `claim_ms`, `claim_attempts`, `claim_polls` | Time from entering native acquisition until success, including retries. Attempts count outer attempts. Polls cover the winning attempt only. These measurements follow a retained claim. They imply no deadline or quality rating. |
| `usb_control`, `usb_stream`, `usb_alt`, `usb_out`, `usb_feedback` | Interface numbers, native alternate setting and descriptor endpoint addresses. A feedback descriptor alone does not establish feedback traffic. |
| `error` and warnings | Last worker error and live warning text including underrun or potential volume changes. The UI labels a previous failed attempt separately and clears it on a successful start. Persistent reports remain in the log folder. |

Automated payload and marker tests exercise deterministic buffers. Error-free counters do not establish sample continuity, physical delivery or signal lock. The app makes no physical verification claim. Unavailable metrics include cumulative USB errors, disconnections, unexpected restarts, failed-claim timing, cause of every reopen, hardware readback after release and an independent payload capture. These are limitations for the Phase 5 review.
