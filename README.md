<h1><img src="macos/branding/Wordmark.png" width="600" alt="Rust in Peace — Bit-perfect. World imperfect."></h1>

**Rust in Peace** is a native macOS player for local DSD and FLAC collections.
It grew out of a love of classical music. You can put a multi-disc recording in
order, listen across movement boundaries without added gaps, and check what
reaches the DAC interface, all in one window.

**Built on [dsd-rust](https://github.com/xenide/dsd-rust) by A.L.**
This fork builds on the original player’s file readers, lossless decoders, DSD
packing, and Core Audio and USB output. The SwiftUI app bundles the Rust player
and shares its playback engine with the command-line and terminal interfaces.

## macOS desktop player

**[Download Rust in Peace 0.1.7 for Apple silicon](https://github.com/Charley023/dsd-rust/releases/download/v0.1.7/Rust-in-Peace-0.1.7-build13-arm64.dmg)**

Rust in Peace 0.1.7 · Build 13 · macOS 13 or later · 2.1 MiB · [Release notes](docs/releases/0.1.7.md)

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
shasum -a 256 "$HOME/Downloads/Rust-in-Peace-0.1.7-build13-arm64.dmg"
```

`2cd1f09b2e05cd8a83f247f61daa1b628ac825424e00c624df87eefdd96315d5`

</details>

### Play your first album

1. Choose **Add folder…** and select the folder containing the tracks. You can
   also drag files from Finder or use **Open With → Rust in Peace**.
2. Choose your DAC under **Output**. Opening the app, adding music, and
   connecting a DAC all leave playback stopped.
3. Double-click the album title to play it in playlist order. Press **⌘I**
   to inspect the active signal path.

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
one track or the whole queue. When you reopen the app, choose **Resume at …**
to continue from a saved position.

### Organize recordings

Use **… → Reorder Playlists…** beside the playlist name to arrange your
playlists. Drag a row or select it and use **Up** and **Down**, then click
**Save**. The picker and playlist destination menus follow this order.
The tracks in each playlist and the current queue stay in place.

- Create playlists from the menu beside the playlist name. Albums start collapsed.
  Use the chevron to open one album or the playlist header button to open all.
- Click an album title once and use the up and down arrows to move the whole
  album, even while another album is playing. You can also drag the title.
  **Sort by Disc and Track** restores the order recorded in the tags.
- Open the menu beside an album title and choose **Move Album to Playlist**.
  Pick another playlist to move the entire section to its end in the same
  track order. Your audio files stay in place.
- The playlist and queue show each track’s duration beside its format.
  For older playlists, times appear as you scroll with the files available.
  Choose **Refresh playlist metadata** to save the times for offline viewing.
- Select a track to see embedded or local cover art and available credits,
  including composer, work, movement, conductor, orchestra, and soloist.
  Use **Refresh playlist metadata** after editing tags.
- **Add folder…** reads supported files directly inside the chosen folder in
  filename order. It skips subfolders. The player never scans your music library.
- Playlists store file references. Removing an entry leaves the recording on
  disk. Ejecting an external drive leaves the entry in place. If playback fails
  because the file is unavailable, reconnect the drive at the same path and retry.

## Formats and playback

| File | What the player reads |
| --- | --- |
| DSF (`.dsf`) | DSD64 through DSD512, up to six channels |
| DSDIFF (`.dff`) | Uncompressed DSD. DST-compressed DFF files are unsupported. |
| SACD image (`.iso`) | DSD64, including losslessly compressed DST, with individual disc tracks |
| FLAC (`.flac`) | PCM up to 24 bits and eight channels |
| Cue sheet (`.cue`) | Track boundaries and titles for DSF, DFF, or FLAC recordings |

Your output must support the recording’s rate and channel count. Rust in Peace
does no resampling, downmixing, software volume adjustment, or conversion between
DSD and PCM. If the player cannot open a compatible path, it reports an error.

**DSD over PCM (DoP)** carries the original DSD bits inside marked PCM frames.
The player uses DoP through Core Audio when the DAC can carry the required rate.
Otherwise it tries **native DSD** over USB if **Allow Native DSD** is on
(the default). Click **Experimental** or the circled exclamation mark for
details. Stop playback to change the setting. With the switch off, tracks
that require native DSD report an error.

**FLAC** decodes to PCM at the
recording’s original sample rate and precision.

**Gapless playback** keeps compatible consecutive tracks on one stream without
adding silence or a crossfade. Silence already in the recording remains.
A change of rate or transport can require the player to reopen the stream.

**Pause** keeps the stream open. **Stop** releases the output for other apps.
During native USB playback the DAC may disappear from the macOS output list
until you stop. If you see **Next output**, that choice applies to the next
playback start. The signal path identifies the device currently playing.

## Read the signal path

Click the summary above the seek bar or press **⌘I**. The inspector follows the
recording through the Rust engine, transport, output interface, and active DAC.

**Why can DSD256 and DSD512 both show 705,600 Hz?** The carrier rate counts
frames. Each DoP frame carries 16 DSD bits per channel, while a native USB frame
in this player carries 32. Read the rate alongside the transport.

| Recording | Transport | Carrier rate |
| --- | --- | ---: |
| DSD256 · 11.2896 MHz | Native DSD | 352,800 Hz |
| DSD256 · 11.2896 MHz | DoP | 705,600 Hz |
| DSD512 · 22.5792 MHz | Native DSD | 705,600 Hz |

Listening tests have included the **Cayin RU7** and **iBasso DC-Elite**.
The [hardware notes](docs/DEVELOPMENT_STATUS.md) distinguish observed playback
from published device limits. In particular, treat DSD256 as the RU7’s specified
USB ceiling. The app reported native DSD512 on one RU7, but that observation
does not establish how the DAC handled the signal internally.

**Engineering diagnostics** shows the stream ID, continuous transitions, buffered
frames, and underruns. These are observations from the player. The inspector
cannot measure the DAC’s internal processing or verify its analogue output.

### If playback is interrupted

An orange **Buffer underrun** warning means the player ran short of audio and
inserted silence. The count accumulates across tracks on the same stream.
Click **×** to dismiss the current warning. A new underrun can bring it back.
The inspector retains the count.

Use **Help → Copy Playback Diagnostics** for a snapshot or
**Help → Show Diagnostic Logs in Finder** for local reports. Review logs before sharing them.
They can contain filenames, paths, and device identifiers. A native USB stream
failure can also include the last few seconds of transfer timing. The player
records no audio in these traces and sends nothing off your Mac. It keeps up to
30 playback reports and 30 USB acquisition logs separately.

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

The desktop app lives on the **`macos-gui` branch**. To build it, use a Mac with
Xcode, the macOS SDK, and a current stable Rust toolchain with Cargo.
The app targets macOS 13 or later and builds for the architecture of your Mac.

```sh
git clone --branch macos-gui https://github.com/Charley023/dsd-rust.git
cd dsd-rust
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
