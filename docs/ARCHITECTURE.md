# Architecture

## Process and playback ownership

The native SwiftUI app bundles a single long-lived Rust helper. SwiftUI manages window state, editable playlists, artwork display, and the user's playback choices. Rust parses containers, resolves the playback target, owns the worker and audio queues, and releases exclusive access at Stop, Quit, or a failed transition.

`macos/Backend.swift` serializes requests on a background dispatch queue. The private protocol uses UTF-8 lines with tab-separated fields and the escapes `%25`, `%09`, `%0D`, and `%0A`. One request has one reply. Diagnostics use stderr. Closing the input pipe joins the worker before the helper exits. The existing `HELLO 1`, `OPEN`, and `IMPORT` replies are compatible with the previous app. The build includes a matching app and helper.

| Request | Responsibility |
| --- | --- |
| `DEVICES` | Enumerate Core Audio devices by UID and name without selecting a playback target. |
| `IMPORT_DETAIL` / `DETAILS` | Resolve a deliberate import or reread metadata for exact track references. Return tags, media type, and source sample rate. |
| `MEDIA_RATE` | Read media type and source sample rate when an older playlist entry lacks them. |
| `SOURCE` | Resolve the playlist entry to its media file for Finder, following the FILE reference of a cue track. |
| `ARTWORK` | Read the selected recording's embedded cover on demand and return hex-encoded bytes and the path of the underlying audio file for a cue entry. |
| `QUEUE` | Replace the ordered queue. Each entry contains its path, optional source track number, and optional index of a surviving occurrence in the previous queue. |
| `NEXT` | Insert entries after the worker's actual current track. Return the insertion index and transport status. |
| `REPEAT` | Select off, track, or queue repeat. The worker applies it at natural completion. |
| `PLAY` | Start the requested queue index on the selected device. An optional offset starts the reader at its supported seek boundary before audio is queued. |
| `SEEK_AT` | Seek to an absolute timestamp in the current track. The queue index guards against a scrub targeting a track that has already advanced. |
| `PAUSE`, `SEEK`, `STOP`, `STATUS`, `QUIT` | Control transport and return the actual playback state. |

## Audio path

The existing reader and transport selection carry stereo DSD256 natively on the Cayin RU7, use DoP where supported, and play FLAC PCM at the source rate. The repeat and album operations reuse ordinary track transitions. The native session may carry its existing USB claim across compatible tracks. True gapless transitions are a separate engineering task.

Explicit resume initializes the reader and progress counters at the landed offset before starting output. It uses the existing seek implementation and sample representation. USB descriptors, claim/transfer code, callback encoding, and audio packing are outside the Session 1 changes.

The playback scrubber previews the target time locally and sends one absolute seek on release. Rust repositions the active reader and reports the actual position at the source's supported seek boundary.

## Metadata and album artwork

Rust reads DSF ID3, DSDIFF DIIN and ID3, FLAC Vorbis comments, cue-sheet text, and the SACD table of contents. It carries album artist, composer, conductor, ensemble or orchestra, soloist, work, movement and movement number, disc and track numbers, date, and genre when the source supplies them. Cue entries take their sheet's metadata and fill missing fields from the referenced file. SACD metadata is limited to the available disc and track fields.

Swift requests artwork for the visible recording. ID3 PIC/APIC and FLAC PICTURE can supply embedded artwork. The front cover takes precedence when present. ImageIO creates a thumbnail at up to 512 pixels; the app stores file references and track metadata in JSON. For local artwork, the app checks the containing folder for images named after the source or named Cover, Folder, Front, Artwork, or Album. A sole image is a fallback. Cue entries can use the audio file's cover, and a tagged disc subfolder can use the parent album cover. There are no remote artwork requests.

## Playlists, queue, and persistence

Each playlist occurrence has a UUID separate from the underlying file path and source track number. A repeat import or queue insertion can contain another occurrence of the same recording. SACD and cue entries group by source file. Audio files group by the combination of album folder, album title, and tagged album artist. Recognizable disc subfolders of one tagged album share the enclosing album folder. Imports sort affected sections by disc and track number, with stable order for ties. The album menu uses the same sort. Playlist sections follow adjacent tracks so manual ordering stays meaningful.

Album headings are regular scrolling rows. The chevron on the left hides or shows the associated tracks. Collapse state belongs to the window and does not affect the saved playlist or playback queue.

Playlist rows show the same disc and track numbers used for sorting, plus media type and source sample rate. DSD rows use MHz, with 11.2 MHz for DSD256 and 2.8 MHz for DSD64. PCM rows use kHz. When a saved row lacks the sample rate, the app reads it on demand from the referenced file.

Double-clicking a playlist track replaces the queue with the clicked track and the tracks below it in that album section, then starts at the clicked track. The album menu can also play the entire section. Both actions create an independent queue. Starting a track with the transport Play button or the track's **Play track** menu action uses the full playlist as a linked queue. The worker resolves edits to a linked queue against the occurrence that is actually playing. Removing that occurrence ends playback and releases the DAC.

The app writes a single atomic `playlists.json` under its Application Support directory. It records playlists, playlist and track selection, preferred output UID, repeat mode, queue, and the most recent position. A missing playback section is valid for older stores. Launch restores the in-memory view and enumerates devices. The helper receives its playback queue when the listener explicitly starts playback or edits the queue. Save points include commands, changes of track, periodic progress, and orderly Quit. Stop and natural queue completion clear the resume position.
