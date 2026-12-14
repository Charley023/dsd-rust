# Architecture

## Process and playback ownership

The native SwiftUI app bundles a single long-lived Rust helper. SwiftUI manages window state, editable playlists, artwork display, and the user's playback choices. Rust parses containers, resolves the playback target, owns the worker and audio queues, and releases exclusive access at Stop, Quit, or a failed transition.

`macos/Backend.swift` serializes requests on a background dispatch queue. The private protocol uses UTF-8 lines with tab-separated fields and the escapes `%25`, `%09`, `%0D`, and `%0A`. One request has one reply. Diagnostics use stderr. Closing the input pipe joins the worker before the helper exits. The existing `HELLO 1`, `OPEN`, and `IMPORT` replies are compatible with the previous app. The build includes a matching app and helper.

| Request | Responsibility |
| --- | --- |
| `DEVICES` / `OUTPUTS` | List Core Audio outputs by UID and name. `OUTPUTS` also returns the default output UID, or an empty field while unavailable. Both queries are passive. |
| `IMPORT_DETAIL` / `DETAILS` | Resolve a deliberate import or reread metadata for exact track references. Return tags, media type, and source sample rate. |
| `MEDIA_RATE` | Read media type and source sample rate when an older playlist entry lacks them. |
| `SOURCE` | Resolve the playlist entry to its media file for Finder, following the FILE reference of a cue track. |
| `ARTWORK` | Read the selected recording's embedded cover on demand and return hex-encoded bytes and the path of the underlying audio file for a cue entry. |
| `QUEUE` | Replace the ordered queue. Each entry contains its path, optional source track number, and optional index of a surviving occurrence in the previous queue. |
| `NEXT` | Insert entries after the worker's actual current track. Return the insertion index and transport status. |
| `REPEAT` | Select off, track, or queue repeat. The worker applies it at natural completion. |
| `PLAY` | Start the requested queue index on the selected device. An optional offset starts the reader at its supported seek boundary before audio is queued. |
| `START` / `START_STATUS` | SwiftUI starts the selected track and polls for completion. The helper returns `PENDING` while the worker opens the source, acquires the output or prefills. Stop and Quit can interrupt this wait. |
| `SEEK_AT` | Seek to an absolute timestamp in the current track. The queue index guards against a scrub targeting a track that has already advanced. |
| `DIAGNOSTICS` | Read a versioned key/value snapshot from the active helper. The GUI can copy it during playback or after a playback error. |
| `PAUSE`, `SEEK`, `STOP`, `STATUS`, `QUIT` | Control transport and return the actual playback state. |

## Audio path

The CLI, TUI and SwiftUI helper use the same Rust playback sessions. A session binds one output device, rate, channel count, carrier and encoding. The device remains open while the feeder reads consecutive compatible tracks. DSD64 on the RU7 normally uses Core Audio DoP at 176400 Hz. Native DSD256 uses 352800 USB carrier frames/s. PCM compatibility also requires matching source bit depth.

`src/sequence.rs` reads queue occurrences ahead of the render cursor. It copies chronological DSD bits per channel into aligned blocks before either packer runs. A DSF's declared sample count excludes unused bits, including in a partial final byte. A carrier word can contain the end of one track and the beginning of the next. Only the terminal partial word uses padding. The Core Audio callback owns the alternating DoP marker throughout the run. Native USB keeps the streaming interface, clock, feedback loop and transfer schedule across a compatible boundary. FLAC feeds its original interleaved codes through the PCM path. Adjacent cue spans of the same FLAC share the decoder and its unread samples. Opening a later span directly still requires a seek.

The timeline measures DSD bits or PCM samples per channel. The worker publishes the occurrence reached by the output counter. Native progress counts audio in successful USB completions, and Core Audio counts frames rendered to a buffer. Neither measures the DAC's analog output time. Queue edits remap occurrences, including duplicates. An edit invalidating prefetched audio flushes and refills the current stream. Intentional pause, seek, skip and edits arriving inside device buffering have different timing from an uninterrupted natural transition. Seeking resets the read-ahead timeline. DSF and FLAC can begin inside a decoded block by dropping its prefix.

An incompatible successor ends the run. The old output drains and the next session negotiates the requested configuration. A missing successor reaches the normal failed-open cleanup path after its predecessor drains. A decoder error can drain an already-queued valid prefix. Paused playback and hardware loss can initiate teardown without waiting for the valid prefix to drain. The worker releases hardware on terminal failure and waits for an explicit playback command. Stop and Quit also release the claim. SwiftUI observes changes to the Core Audio device list and default output. It asks the helper for a fresh snapshot after enumeration settles. The first snapshot keeps an available saved UID or uses the macOS default. Subsequent snapshots select a newly added output, preferring the default if several arrive together. Removing the selected device falls back to the default. With no available default, playback waits for a selection.

A native USB claim can hide the active UID from Core Audio. The picker retains that device during native playback and refreshes after release. If another output was selected during the stream, a three-second grace period prevents the released DAC from overriding it as macOS re-enumerates. Output selection changes apply on the next explicit playback start. Device notifications never start a session.

Stop signals the active startup from outside the worker queue. Commands following Stop use a fresh cancellation flag. Both transports check for cancellation during prefill. A reader blocked in an OS file operation can outlive the session. Its thread owns media and queue data only. On teardown the worker gives the feeder up to 200 ms to join before continuing to release the output. The app explicitly requests Quit and surfaces a failed native handback.

Core Audio registers its restore information before attempting format changes. Setup waits for the selected physical and virtual sample layouts, then verifies both before each callback start. Native output checks scheduling, completion status and per-microframe byte counts. Only unscheduled submissions can be tried again at the same bus time. An uncertain or incomplete transfer ends the stream. Two seconds without native output completions, valid updates from an explicit feedback endpoint, or Core Audio callbacks trigger the corresponding watchdog. USB teardown aborts the pipes, resets the alternate setting and drains outstanding callbacks before freeing their buffers. If IOKit never returns a transfer, its memory stays allocated until helper exit so a late callback has valid storage. The release path still closes the interfaces and requests re-enumeration. A failed request identifies the device and recommends reconnecting it.

`STATUS` retains its original 12 fields. Its warning text includes producer underruns during active playback. `DIAGNOSTICS` returns the version and alternating key/value fields. Active fields include source format, carrier/rate, queue index, elapsed carrier frames in the track, submitted or queued audio awaiting consumption, underruns and continuous transitions reached in the run. Idle diagnostics retain an acquisition failure even if the selected output could not be resolved before creating a worker. The exclusive and mixing fields describe host-side configuration. A DAC panel observation or digital capture is separate evidence.

Native output schedules 32 consecutive four-millisecond transfers, covering 128 ms. The dedicated USB thread requests user-initiated scheduling priority only for the lifetime of the native stream. The native reader reserves at least 136 ms to cover the initial schedule and two more transfers. Short recordings can start as soon as the reader reaches the end. The default reader queue remains 500 ms. The native queued-frame count includes in-flight transfers, so it can exceed the capacity of the reader ring alone.

The single feedback read checks the bus clock before submission and can move to a future frame because it carries only rate information. Audio always uses consecutive bus frames. If the controller rejects an expired audio request with `kIOReturnIsoTooOld`, the engine stops immediately. A later start requires explicit user action. At failure, the helper records the next output frame, sampled bus frame when available, last interval between output completions, configured window and feedback counts.

## Automatic diagnostic reports

`src/diagnostics.rs` serves the desktop helper, CLI Play and TUI. The control thread records opening and stopped state, samples progress in memory and replaces a private recovery file at track or pause changes and about every five seconds during playback. The render and USB completion paths perform no routine logging or disk writes. Accumulating underruns produce one report per burst, with a second of stable playback separating bursts. Failure reports include the available context, error chain and up to 8 KiB of recent tracing output. Rust panics also capture a backtrace. Diagnostic failures are best effort and do not change playback decisions.

The helper receives the app PID and macOS version through its environment. Managed EOF without QUIT records a lost app connection. Swift saves helper launch errors and captures the last snapshot when the helper dies by signal. If both processes disappear, the next player launch promotes orphaned snapshots to unexpected-exit reports after checking for live PIDs. Such reports identify the last observed state, which may precede the failure. They cannot distinguish a crash from a forced exit. Orderly exit removes the pending file.

The default directory is `~/Library/Logs/DSD Player/`. Reports use owner-only permissions and stay local. Rust prunes to 30 reports at startup and after writing an event. The test suites override the directory with `DSD_PLAYER_LOG_DIR` to isolate synthetic failures.

## Metadata and album artwork

Rust reads DSF ID3, DSDIFF DIIN and ID3, FLAC Vorbis comments, cue-sheet text, and the SACD table of contents. It carries album artist, composer, conductor, ensemble or orchestra, soloist, work, movement and movement number, disc and track numbers, date, and genre when the source supplies them. Cue entries take their sheet's metadata and fill missing fields from the referenced file. SACD metadata is limited to the available disc and track fields.

Swift requests artwork for the visible recording. ID3 PIC/APIC and FLAC PICTURE can supply embedded artwork. The front cover takes precedence when present. ImageIO creates a thumbnail at up to 512 pixels; the app stores file references and track metadata in JSON. For local artwork, the app checks the containing folder for images named after the source or named Cover, Folder, Front, Artwork, or Album. A sole image is a fallback. Cue entries can use the audio file's cover, and a tagged disc subfolder can use the parent album cover. There are no remote artwork requests.

## Playlists, queue, and persistence

Each playlist occurrence has a UUID separate from the underlying file path and source track number. Multi-selection uses these UUIDs. The app processes selected entries in playlist order, preserves selected groups during moves, and saves the first selected occurrence for relaunch. A repeat import or queue insertion can contain another occurrence of the same recording. SACD and cue entries group by source file. Audio files group by the combination of album folder, album title, and tagged album artist. Recognizable disc subfolders of one tagged album share the enclosing album folder. Imports sort affected sections by disc and track number, with stable order for ties. The album menu uses the same sort. Playlist sections follow adjacent tracks so manual ordering stays meaningful.

Album headings are regular scrolling rows. The chevron on the left hides or shows the associated tracks. Collapse state belongs to the window and does not affect the saved playlist or playback queue.

Playlist rows show the same disc and track numbers used for sorting, plus media type and source sample rate. DSD rows use MHz, with 11.2 MHz for DSD256 and 2.8 MHz for DSD64. PCM rows use kHz. When a saved row lacks the sample rate, the app reads it on demand from the referenced file.

Double-clicking a playlist track replaces the queue with the clicked track and the tracks below it in that album section, then starts at the clicked track. The album menu can also play the entire section. Both actions create an independent queue. Starting a track with the transport Play button or the track's **Play track** menu action uses the full playlist as a linked queue. The worker resolves edits to a linked queue against the occurrence that is actually playing. Removing that occurrence ends playback and releases the DAC.

The app writes a single atomic `playlists.json` under its Application Support directory. It records playlists, playlist and track selection, preferred output UID, repeat mode, queue, and the most recent position. A missing playback section is valid for older stores. Launch restores the in-memory view and enumerates devices. The helper receives its playback queue when the listener explicitly starts playback or edits the queue. Save points include commands, changes of track, periodic progress, and orderly Quit. Stop and natural queue completion clear the resume position. A playback failure preserves the last observed bookmark for an explicit retry.
