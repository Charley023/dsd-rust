<h1><img src="macos/branding/Wordmark.png" width="600" alt="Rust in Peace — Bit-perfect. World imperfect."></h1>

**Rust in Peace** is a native DSD player for macOS and external USB DACs.
It was built for listening to classical albums, from DSF downloads to SACD
images with DST-compressed audio. Open an ISO directly and choose a movement,
or play the entire album. Compatible tracks share one stream for gapless playback.

The player sends the original DSD bits via DSD over PCM (DoP) or native USB.
It never converts DSD to PCM, resamples, or applies DSP. You choose which
recordings to add and when to take control of the DAC.

Built on [A.L.’s dsd-rust](https://github.com/xenide/dsd-rust) with a native
SwiftUI interface and a shared Rust playback engine.

**[Download Rust in Peace 0.1.9 for Apple silicon](https://github.com/Charley023/rust-in-peace/releases/download/v0.1.9/Rust-in-Peace-0.1.9-build26-arm64.dmg)**

Build 26 · macOS 13 or later · 2.45 MiB · [Release notes](docs/releases/0.1.9.md)

[First album](#play-your-first-album) · [Edit metadata](#edit-recording-metadata) · [Native DSD and DoP](#native-dsd-and-dop) · [DAC examples](#read-the-signal-path) · [Troubleshooting](#if-playback-is-interrupted) · [Build from source](#build-from-source)

## What changed in 0.1.9

- **Choose the DSD transport.** Stop playback and select **Automatic**,
  **DoP only**, or **Native only** beside Output. The player checks USB
  compatibility and clock feedback before reporting a native start.
- **Change formats between tracks.** When the rate, channel count, or transport
  changes, the player releases the DAC and waits at least one second before
  setting up the next stream. Compatible queued tracks stay gapless.
- **Find the playing album.** Album covers appear beside titles. Scroll past
  the playing album and its heading stays visible. Scroll back up to see
  earlier albums. Expanding large playlists now updates the table in one batch.
- **Edit the queue during native playback.** Play Next preserves audio already
  submitted to the DAC. If the next track is already buffered for USB output,
  your selection follows it.

> **iBasso DC-Elite** — Select **DoP only** before listening. Switching to
> native DSD512 can produce harsh output. The one-second delay has yet to
> be verified on hardware for this issue.

## Install

1. Quit any running copy of Rust in Peace or DSD Player.
2. Open the DMG and drag **Rust in Peace** onto **Applications**.
3. Eject the disk image and launch **Rust in Peace** from Applications.

The app includes its Rust helper. No separate installation of Rust or Xcode
is needed. When updating, replace the app in Applications. Your playlists and
preferences are stored separately.

**Signing.** This personal build is ad hoc signed and has no Apple notarization.
macOS may block it on first launch. You can also [build from source](#build-from-source).

<details>
<summary>Verify the download with SHA-256</summary>

If you saved the DMG in Downloads, run this command in Terminal and compare the
result with the checksum below.

```sh
shasum -a 256 "$HOME/Downloads/Rust-in-Peace-0.1.9-build26-arm64.dmg"
```

`0b3bd8e7ac508ee1573bb50ca27d4cd9efe3e03014af1292d688c9358a432510`

</details>

## Play your first album

1. Connect a DSD-capable DAC, set a comfortable volume on your hardware,
   and select the DAC under **Output**.
2. Drag files or folders from Finder, or use **Add files…** or **Add folder…**.
   **Importing recordings…** appears while the player searches the
   selected folders and their subfolders. An SACD ISO opens as individual
   tracks. Finder’s **Open With → Rust in Peace** also works for single files.
3. Double-click the album title to play it, even when the album is collapsed.
   Press **⌘I** to see the source rate, active transport, and output device.

Launching the app, opening files, and connecting a DAC never start playback
or claim the device. The app restores your queue and position silently.
Choose **Resume at …** to continue listening.

### Choose what plays next

A **playlist** is the collection you keep. The **queue** is what plays next.
How you start a recording determines where playback stops.

| Action | What plays with Repeat off |
| --- | --- |
| Double-click an album title, even when collapsed | The whole album |
| Double-click a track | That track through the end of its album |
| Select a track while stopped and press **Play** | That track onward through the playlist |

Right-click a track or open an album’s menu to play it next or append it to the
queue. Open **Queue** to reorder or remove upcoming tracks. **Repeat** can loop
one track or the whole queue.

### Organize recordings

- **Playlists.** Use **…** beside the playlist name to create or rename a
  playlist. With two or more playlists, choose **Reorder Playlists…**, drag
  rows or use **Up** and **Down**, then click **Save**.
- **Albums.** Albums start collapsed. Expand one with its chevron or use the
  playlist header to expand all. Drag an album title to reorder it, or select
  it and use the arrow buttons. The album menu offers **Sort by Disc and Track**
  and **Move Album to Playlist**. Moving an album leaves the audio files in place.
- **Credits and artwork.** Select a track to see available cover art, composer,
  work, movement, conductor, orchestra, and soloist. The playlist and queue
  show each track’s format, rate, and duration. Use **Refresh playlist metadata**
  after editing tags in another app or to store durations before ejecting a drive.
- **Folders and drives.** Folder imports skip dot-prefixed entries and links
  to directories. Select a parent and child folder together and each track is
  added once. Adding the folder again later can create duplicates. The player
  never monitors folders for changes. Reconnect external drives at the same
  path so the playlist can find your recordings.

## Edit recording metadata

Stop playback, select a DSF file or SACD track, and click the pencil
beside **Recording details**. Use the arrows to move between tracks in that
album. At either end, the corresponding arrow is disabled. If you have unsaved
changes, you can save, discard, or stay on the current track.

To make credits consistent across an album, start with a track that has the
right names. Use **+** and **−** to adjust the list or **Copy from Artist** to
fill in **Album artist**. Select **Apply changed fields** and check the count
before saving. To reuse an existing credit unchanged, select **Use this value
across the album**. For DSF artist-only edits, the count can include tracks
under different album artist headings in the same playlist if their album
title and folder match.

| Source | Where your edits go |
| --- | --- |
| DSF | **Save to DSF…** writes tags and optional front cover art to the file. The player verifies the tags and compares the audio byte for byte before replacing the original. |
| SACD ISO | Corrections stay in the player’s playlist store, keyed by image path and track. **Restore original metadata** removes the local edits for that track. |
| DSDIFF, FLAC and cue sheets | Read-only in the player. |

> **Back up DSF files before editing.** Leave room on the source drive for a
> temporary copy of the largest file. The player saves one file at a time.
> If a batch stops, completed edits remain in place. The player keeps no backup.

## Formats and playback

| Source | Playback |
| --- | --- |
| DSF (`.dsf`) | DSD64 through DSD512, up to six channels |
| SACD image (`.iso`) | DSD64, raw or losslessly compressed with DST. The player prefers the stereo area when available. |
| DSDIFF (`.dff`) | Uncompressed DSD only. DST-compressed DFF is unsupported. |
| FLAC (`.flac`) | PCM at the original rate and precision, up to 24 bits and eight channels |
| Cue sheet (`.cue`) | Track boundaries and titles for DSF, DFF, or FLAC recordings |

The output must support the recording’s rate and channel count. The player
reports an error if it cannot open a compatible path. It never downmixes or
adjusts the volume in software.

**Gapless playback** keeps compatible consecutive tracks on one stream without
adding silence or a crossfade. Silence in the recording remains. A change of
rate, channel count, or transport starts a new stream after the one-second
release interval. Changing only the file type adds no delay.

## Native DSD and DoP

Rust in Peace tries **DoP first** by default.
The standard macOS Core Audio path does not send raw DSD. With DoP, the player
packs the original DSD bits into specially marked PCM frames and the DAC
extracts them unchanged.

A DAC can support a higher DSD rate over native USB than it can carry over
DoP. For example, DSD512 requires a 1,411.2 kHz PCM carrier over DoP. If that
rate is unavailable, Rust in Peace can use dsd-rust to bypass Core Audio and
temporarily take direct control of a compatible DAC’s USB interfaces.

Stop playback to choose **DSD mode** beside **Output**. Both methods
preserve the original DSD bits.

| DSD mode | DoP carrier available | DoP carrier unavailable |
| --- | --- | --- |
| Automatic (default) | Play via DoP | Try native DSD over USB |
| DoP only | Play via DoP | Report an unsupported rate |
| Native only | Require native USB | Require native USB |

Check that your DAC supports DoP at the recording’s rate. Core Audio only
reports carrier capacity. Native USB requires an identifiable high-speed USB
Audio Class 2 device with a compatible 32-bit, MSB-first raw DSD interface.
The player stops if it cannot identify a unique compatible setting. It cannot
verify decoding inside the DAC.

The 0.1.8 **Allow Native DSD** switch corresponds to Automatic
when on and DoP only when off.

> **Experimental.** Native USB playback can encounter connection failures or
> interruptions. Future macOS updates may affect or prevent direct USB access.
> The DAC may temporarily disappear from the macOS output list while in use.

**Pause** holds the stream open. **Stop** releases the output for other apps.
If you see **Next output**, that selection applies to the next playback start.

## Read the signal path

Click the summary above the seek bar or press **⌘I** during playback. The
[signal path](docs/SIGNAL_PATH.md) shows what the player is sending to the
DAC interface. It cannot measure processing inside the DAC or its analogue output.

These are examples from listening tests across development builds using
stereo DSF recordings. Other DACs and macOS versions may behave differently.

| DAC | Recording | Active transport | Carrier rate |
| --- | --- | --- | ---: |
| Cayin RU7 | DSD256 · 11.2896 MHz | Native DSD | 352,800 Hz |
| iBasso DC-Elite | DSD256 · 11.2896 MHz | DoP | 705,600 Hz |
| iBasso DC-Elite | DSD512 · 22.5792 MHz | Native DSD | 705,600 Hz |

**Why does the DC-Elite show 705,600 Hz twice?** Each DoP frame carries
16 DSD bits per channel. The native USB path packs 32. The same carrier rate
can therefore carry twice as many DSD bits. Read the transport alongside the rate.

Treat **DSD256** as the RU7’s specified USB limit. See the
[hardware notes](docs/DEVELOPMENT_STATUS.md) for the test history.

### If playback is interrupted

- **A track won’t start.** Check **Output** and confirm the drive is connected.
  Check the DSD mode and whether the DAC supports the selected method at
  the recording’s rate.
- **The DAC is unavailable to another app.** Press **Stop**. A paused stream
  still holds the device. If the DAC fails to return after stopping, reconnect it.
- **An orange Buffer underrun warning appears.** The player ran short of audio
  and inserted silence. The count accumulates across tracks on the same stream.
  Click **×** to dismiss the current warning. **Engineering diagnostics** retains
  the count, stream ID, buffered frames, and continuous transition count.

Use **Help → Copy Playback Diagnostics** for a snapshot or
**Help → Show Diagnostic Logs in Finder** for local reports. For problems after a pause,
the native DSD reports include file read timing and buffer levels around
resume. If you share a report, include the app version and build from
**About Rust in Peace**, macOS version, DAC, recording format, and transport.

Review reports before sharing. They can contain filenames, paths, device
identifiers, and USB transfer timing. The player records no audio in these
traces and sends nothing off your Mac. It keeps up to 30 playback reports
and 30 USB acquisition logs separately.

## Keyboard and macOS controls

| Shortcut | Action |
| --- | --- |
| **⌘O** / **⇧⌘O** | Add files / add a folder |
| **Space** | Play, pause, or resume |
| **⌘.** | Stop |
| **⌘←** / **⌘→** | Previous / next track |
| **⌥⌘←** / **⌥⌘→** | Seek back / forward five seconds |
| **⌘I** | Show or hide the signal path |

The Dock menu, media keys, and macOS Now Playing controls follow the active
session. The display can sleep during playback. System sleep stops playback,
and waking the Mac leaves it stopped.

## Build from source

To build the desktop app from `main`, use a Mac with Xcode, the macOS SDK,
and a current stable Rust toolchain with Cargo.
The app targets macOS 13 or later and builds for the architecture of your Mac.

```sh
git clone https://github.com/Charley023/rust-in-peace.git
cd rust-in-peace
./macos/build.sh
open "target/gui-build/Rust in Peace.app"
```

Copy the built app to Applications to run it independently of the checkout.

## Command line and terminal player

The desktop build also produces the `dsd-rust` executable. From the repository
root, run these commands with your own file paths.

```sh
player=./target/gui-build/release/dsd-rust
"$player" devices --formats
"$player" info "album.dsf"
"$player" play "album.dsf" --device "DC-Elite"
"$player" tui ~/Music
```

Use `"$player" play --help` for device and buffer options. The
[original dsd-rust guide](https://github.com/xenide/dsd-rust/blob/1701fd01eddad49dfdc75bb3226f26e2476abf91/README.md)
covers the upstream terminal controls and audio design.

## Project notes

- [Signal path](docs/SIGNAL_PATH.md) explains each reading and what it can establish.
- [Architecture](docs/ARCHITECTURE.md) describes the SwiftUI app and persistent Rust helper.
- [Testing](docs/TESTING.md) separates automated audio checks from listening tests on hardware.
- [Development status](docs/DEVELOPMENT_STATUS.md) records build checks, DAC observations, and known issues.
- [The Analogue Within](docs/BRANDING.md) tells the story behind the name and artwork.

## Development

Rust in Peace began with a classical music listener’s wish to play DSD albums
on a Mac at their original rates, without gaps between movements.

| Contributor | Role |
| --- | --- |
| [Charley023](https://github.com/Charley023) | Sets the product direction, defines the listening experience and visual identity, tests playback on physical DACs, and approves releases. |
| [OpenAI Codex](https://openai.com/codex/) | Assists with software architecture, Rust and SwiftUI implementation, playback engineering, debugging, automated tests, and documentation. |

## Credits and license

Rust in Peace started from [A.L.’s dsd-rust at `1701fd0`](https://github.com/xenide/dsd-rust/commit/1701fd01eddad49dfdc75bb3226f26e2476abf91).
Special thanks to A.L. for the work on SACD and DST decoding, DSD bit ordering,
device negotiation, and native USB streaming that made this player possible.

This fork adds the SwiftUI listening window, album and queue management,
classical metadata and artwork, macOS integration, and the signal path inspector.
It also extends the shared Rust engine with continuous track sequencing,
additional format validation, and device recovery work.

The software is distributed under the [MIT License](LICENSE).
The original copyright notice, **Copyright (c) 2026 A.L.**, is preserved in
the repository and the app bundle.
