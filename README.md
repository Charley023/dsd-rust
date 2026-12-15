<img src="macos/branding/Wordmark.png" width="600" alt="Rust in Peace — Bit-perfect. World imperfect.">

**Rust in Peace** is a minimalist, album-oriented native DSD music player for macOS built on the `dsd-rust` command-line player.
It sends DSD to the DAC natively or through DSD over PCM (DoP) 1.1 and plays PCM at
the recording's original sample rate and bit depth. Exclusive playback preserves the
original samples without resampling, mixing or attenuation.

It reads DSF, DSDIFF, FLAC, and SACD disc images, and splits a file that holds a whole
side into tracks where a cue sheet sits beside it.

## macOS desktop player

Build the local SwiftUI app from this checkout with `./macos/build.sh`. Open
`target/gui-build/Rust in Peace.app` in Finder. The app bundles its own Rust helper.
All GUI build products go under `target/gui-build`, separate from the CLI in `target/release`.

For local installation, copy the whole **Rust in Peace.app** into Applications. The app is
ad hoc signed for local use. Keep the helper and resources inside the bundle. The built app
needs no checkout, Rust toolchain or separate command-line installation. To update, quit the
running app, rebuild with the same command and replace only the app bundle. Run
`tests/check-standalone.sh` after rebuilding to check a separate copy.

Upgrading from DSD Player? Quit the old app before opening Rust in Peace. Both use the
same playlists, playback preferences and diagnostic folders. The app menu includes
**About Rust in Peace**. See [The Analogue Within](docs/BRANDING.md) for the artwork and design notes.

Use the menu beside the playlist name to create, rename, or delete a playlist. Drag files
from Finder into the window, or choose **Add files…**. Each import appends to the selected
playlist. Cue sheets and SACD images expand into individual tracks. **Add folder…** imports
supported recordings directly inside the folder you choose, in filename order.

Finder → Open With → Rust in Peace adds supported files to the selected playlist without
starting playback. The app registers as an alternate viewer. Only SACD images are supported
among ISO files. The normal cue and disc track expansion rules apply.

Select a track, Command-click for individual selections, or Shift-click for a range.
Use the arrows beneath the list to reorder the selection. Delete and the minus button remove
selected entries from the playlist and keep the audio files on disk. Right-click to remove,
copy to another playlist, play next, or add to the queue. Edits save automatically.

The arrow button to the right of the playlist menu collapses every album in the current
playlist. When all are collapsed, it expands them. Click a chevron for one album.
Drag an album title and release at the insertion line to move the whole album.
Both expanded and collapsed albums keep their track order. Hold near the top or
bottom of the playlist to scroll. Press Escape or release outside the list to cancel.
Double-click an album title to replace the queue with that album in playlist order
and start its first track. This also works when the album is collapsed.

Double-click a track to play from that point in the album as a separate queue. Starting
with the transport Play button links the queue to the playlist. Removing the playing
entry from a linked playlist stops playback. Other playlists can be edited independently.

**Output** automatically selects a newly connected audio output. If the selected device
disappears, the player selects the macOS default output. During playback, **Next output**
shows a new choice for the next explicit playback start. **Device** shows the current stream.
Connecting a device leaves idle playback stopped.

Choose the DAC under **Output**, select a track, and press **Play**. Space pauses or
resumes the current track. The arrows select tracks while stopped and skip tracks
during playback. The five-second buttons seek within the current recording.

Click the summary above the scrubber or press **⌘I** to expand the
[signal path](docs/SIGNAL_PATH.md). It separates the recording from the active transport,
output and DAC. Expand **Engineering diagnostics** for stream identity, buffering, joins
and available USB measurements. For example, stereo native DSD256 on a Cayin RU7
can show a source rate of 11.2896 MHz and a USB frame rate of 352800 Hz. Stop releases
the output. Consecutive compatible tracks share a stream, including native DSD and DoP.
**Help → Copy Playback Diagnostics** reports the source and carrier clocks, continuous transitions and
buffer underruns. The [RU7 acceptance procedure](docs/TESTING.md#phase-3--cayin-ru7-acceptance)
covers listening tests and DAC release. Quitting closes the helper's input and waits for its playback worker to finish.

Playback failures, buffer underruns and unexpected exits automatically leave local
reports in `~/Library/Logs/DSD Player/`. Choose **Help → Show Diagnostic Logs in Finder**
and open the newest `.log`. After an abrupt exit, reopen the player once to recover
the last snapshot. A `.pending` file is normal while the player is running.
The player keeps the latest 30 reports. Review them before sharing because they can
contain recording names, paths and device identifiers. Nothing is uploaded.

Use **Space** to play or pause, **⌘.** to stop, **⌘← / ⌘→** to step tracks and
**⌥⌘← / ⌥⌘→** to seek five seconds. **⌘O** adds files and **⇧⌘O** adds folders.
The Dock menu follows the player state. Media keys and system Now Playing are available
during an active session. Playback allows display sleep. Explicit system sleep requests
Stop and wake stays silent. See the [Phase 4 checks](docs/TESTING.md#phase-4-acceptance).

The playlist groups albums and exposes whole-album actions in each section. Select a
track to see available classical metadata and embedded or local cover art. Use **Queue**
to play, reorder, or remove upcoming entries, and **Repeat** to loop a track or the
queue. At launch the app restores its session silently. **Resume at …** starts playback
at the saved position when you choose it.

See [the architecture](docs/ARCHITECTURE.md) for the Swift–Rust boundary and
[the testing guide](docs/TESTING.md) for automated and RU7 checks.

## Usage

```
dsd-rust devices                       # output devices, and the DSD rates they accept
dsd-rust devices --formats             # plus every stream format each device advertises
dsd-rust info track.dsf                # tags, container, rate, channels, duration
dsd-rust play track.dsf                # play on the default output device
dsd-rust play album.flac               # PCM, at the file's own rate and width
dsd-rust play disc.iso                 # every track of a SACD image, in order
dsd-rust play side.dsf                 # split into tracks by side.cue, if that is there
dsd-rust play *.dsf --device "D50"     # pick a device by name fragment or UID
dsd-rust tui ~/Music                   # browse, play, and watch the transport
```

`play` options: `--shared` leaves the device available to other apps, `--buffer-ms`
sizes the reader queue (500 ms by default, at least 136 ms for native USB), and
`--buffer-frames` overrides the device IO buffer size. Both `--shared` and
`--buffer-frames` are Core Audio settings: a file that has to go over native DSD is
refused under `--shared`, because that path claims the DAC outright.

Files play in the order given, and the device is resolved once for the whole list: holding a
device exclusively moves the system default output elsewhere, so re-resolving between tracks
would pick the wrong one. A playlist may mix DSD and PCM and mix rates within either; the
device is reconfigured for each track. A disc image joins the list as the tracks it holds, and
so does a file a cue sheet splits.

## Tags

Every container can name the recording, and `info`, the file browser, and the transport all
show what they carry. DSF files keep an ID3v2 tag past the audio; DSDIFF files keep the
artist and title in an edited-master information chunk, which may sit either side of the
sound data; FLAC files keep a Vorbis comment; a SACD image names its album and every track
in the disc's own text blocks. Only the title, artist, album, and track number are read:
artwork and the rest of a tag are skipped. A file with no tags, or one whose tag will not
parse, still lists and plays under its filename.

```
dsd-rust info track.dsf
track.dsf
    title       So What
    artist      Miles Davis
    album       Kind of Blue
    track       1
    container   DSF
    format      DSD64 (2.8224 MHz), 2 ch
```

## Cue sheets

A rip of a disc to one file keeps its track boundaries in a `.cue` sheet beside it. Where one
is there, the file opens as the tracks the sheet describes rather than as one long recording:
`play side.dsf`, `info side.dsf`, and the file browser all go through the sheet, and naming
the sheet itself does the same. Each track plays only its own stretch of the file, seeks
within it, and reports its own duration, so nothing about the transport tells them apart from
separate files.

A sheet's `TITLE` and `PERFORMER` name the album, and a track's own name that track; a track
that gives no performer takes the album's. Times are read to the frame the sheet counts in, a
seventy-fifth of a second, which is a whole number of DSD bytes and of PCM frames at every
rate this player handles, so a boundary lands exactly where the sheet put it. A track runs to
the start of the next one, so a pregap plays at the end of the track before it rather than
being dropped. Data tracks are skipped, and the audio tracks either side keep their numbers.

```
dsd-rust info side.dsf
side.cue track 2
    title       Freddie Freeloader
    artist      Miles Davis
    album       Kind of Blue
    track       2
    container   DSF
    format      DSD64 (2.8224 MHz), 2 ch
    duration    9:46.00
```

The sheet does not have to name the file under the name it now has: a sheet that still names
the `.wav` it was ripped from finds the `.dsf`, `.dff`, or `.flac` beside it under the same
stem. A sheet naming several files gives each file only its own share of the tracks. A SACD
image carries its own track list, so a sheet beside one is ignored; a sheet that names an
image as its audio is refused, because an image is a disc rather than one stream.

## Terminal UI

`dsd-rust tui [dir]` opens a file browser over `dir` (the working directory by default),
showing folders, disc images, and playable files only. A file a cue sheet splits lists and
opens the way a disc image does, and the sheet itself is not listed, so the folder's playlist
holds the music once rather than twice. A tagged file lists under its track
number and title, an untagged one under its filename, and either way the pane keeps the order
the files sort in on disk. A disc image opens like a folder, listing the tracks inside it in
the order the disc numbers them, and a cue sheet's tracks list the same way. It takes the same `--device`, `--shared`, `--buffer-ms`,
and `--buffer-frames` options as `play`.

```
 ↑↓ / j k     move             enter / → / l   open folder or play file
 ← / h        parent folder    space           play/pause
 s            stop             n / p           next / previous track
 , / .        back / on 5 s    q / esc         quit
 r            re-read folder   - / +           volume, 1 dB a press
```

Playing a file queues the rest of the listing from that file on, in the order the pane shows
it -- the folder's other files, or the disc image's remaining tracks.
Pausing and seeking keep the DAC fed with DoP silence rather than stopping the stream, so the
DAC holds DSD lock and neither costs a relock. Seeking drops what is queued and restarts the
reader at the new position, so the jump takes about as long as it takes to refill. The debug
pane shows what the device settled on and what the transport is doing right now. Above it the
transport names the recording, artist and title with the album beneath, falling back to the
filename for a file that carries no tags:

```
device     Topping D50  exclusive, mixing off
transport  integer 24 bit, DoP 352800 Hz
io buffer  512 frames (1.5 ms)
queue       50%   44100 of 88200 frames
underruns  0 frames (0 ms of DSD silence)
frames     10584000 of 42336000
stream     5644800 bit/s per channel, 84672000 bytes per channel
```

A rising `underruns` count means the reader is not keeping up; raise `--buffer-ms`. A `queue`
that sits near 0% is the same warning before it becomes audible.

### Volume

`-` and `+` move the output device's own volume control a decibel a press, and the debug pane
shows where it sits. It is the same control the macOS slider drives, which matters for a DAC
with no knob of its own: claiming the device exclusively moves the system default output
elsewhere, and the slider and the media keys follow the default, so they land on some other
device for as long as a track is playing.

The control belongs to the device, not to the player. A USB DAC that carries a volume feature
unit takes the setting over its control endpoint and attenuates internally, so the samples on
the wire are still the file's own and the volume costs nothing in bit depth here. A device
that exposes no control at all -- an HDMI or DisplayPort output, say -- has nothing to move,
and the keys say so rather than scaling the samples: this player has no gain stage of its own
and will not grow one.

A DAC being streamed native DSD is the exception. It has left Core Audio for the duration of
the track, so the keys have nothing to set until it is handed back.

## PCM

A FLAC file is decoded and handed to the device at its own sample rate and width. The device
is claimed the same way a DSD file claims it -- hog mode, mixing off where the device offers
the switch, and the stream format set to the file's rate -- so macOS neither resamples the
file nor mixes anything else into it. A DAC that does not offer the file's rate is told so
rather than played to at a rate it does offer: resampling is the one thing this player will
not do.

Samples are left-justified into the same 24-bit word DoP frames use, which is a shift by a
power of two and so exact; a 16-bit file reaches the DAC as the codes it stores, scaled but
never rounded. FLAC wider than 24 bits is refused rather than truncated.

Seeking uses the file's seek table where it has one, so a jump costs a single read. A file
written without one is decoded forward to the target instead, which is why only a seek
backwards through such a file takes a moment.

## SACD disc images

A `.iso` rip of a SACD is a whole disc, so it opens as a list of tracks: `play disc.iso`
plays all of them in order, and the file browser descends into the image the way it descends
into a folder. The two-channel area is used where the disc has one, and the multichannel area
where it does not.

Almost every SACD stores its DSD compressed with DST, so an image is decoded rather than
copied: the arithmetic coder, the prediction filters and the probability tables are read from
each frame and reset at its start. DST is lossless, so what reaches the DAC is the DSD the
disc was mastered with, bit for bit. Decoding runs at about twenty times real time per core
for stereo DSD64, so it keeps ahead of playback with room to spare.

Because every frame stands on its own, a seek needs no history: the track's sectors are
halved by the timecode each audio frame carries, which finds the frame holding the target in
about twenty reads rather than by decoding the distance.

## Native DSD

Some DACs top out at a PCM rate too low to carry the file as DoP. DoP packs 16 DSD bits into
each 24-bit frame, so DSD256 needs a 705600 Hz carrier; a DAC whose PCM ceiling is 384000 Hz
cannot reach it however willing the DAC is. Those DACs usually can still play the rate, over
an alternate setting Core Audio never offers because its format is `RAW_DATA` rather than PCM.

When the chosen device advertises no PCM rate able to carry a file, `play` takes that path
instead. It packs 32 DSD bits per channel into each USB frame with no markers and no carrier,
and paces the stream from the DAC's own feedback endpoint.

Before it does, it checks whether the device is really out of carrier. Core Audio derives the
formats it advertises from the intersection of the streaming alternate settings with the clock
ranges, and that intersection is sometimes narrower than what the hardware takes. Where the
DAC's own clock range report claims a DoP carrier rate Core Audio does not advertise, `play`
sets that rate, reads back what stuck, and puts the device where it found it. A DAC that
answers yes plays over DoP and never touches the interface claim below. The probe runs once
per rate per session, and only for rates the two sources disagree on.

Reaching it means taking the device away from macOS. USB audio runs in a userspace daemon,
`usbaudiod`, which holds the audio interfaces and will not give them up. It re-acquires them
after a device enumerates, though, so `play` re-enumerates the DAC and claims the interfaces
in the window before the daemon does, then holds them for the session. No kernel extension,
no system extension, and no change to System Integrity Protection.

`devices` reports both paths, so the difference is visible before playing anything:

```
* Cayin RU7 Playback
    dop       176400/DSD64 352800/DSD128
    native    88200/DSD64 96000/DSD64 176400/DSD128 192000/DSD128 352800/DSD256 384000/DSD256
```

The native rates come from the DAC's own clock range report rather than from what the
endpoint could carry, so they are rates it will actually accept.

The cost is that claiming the DAC drops it off the USB bus for a moment and takes it away
from every other application until playback ends, which is heavier than Core Audio's hog
mode. While a native track is playing the DAC belongs to `dsd-rust` alone, so it does not
appear in `devices` and no other application can open it. Playback hands it back the same way it took it, by re-enumerating: releasing the
interfaces alone is not enough, because `usbaudiod` only looks at a device as it enumerates,
so a device it lost would stay missing until physically replugged. Ctrl-C hands it back too.

The DAC that plays natively is the one the target resolves to, matched by name against the
USB product string: Core Audio and USB name the same device differently -- "Cayin RU7
Playback" against "Cayin RU7" -- so whichever name contains the other counts as a match. A
DAC whose two names have nothing in common needs its USB name passed to `--device`, which
`devices` lists on the `native` line.

## What "bit-perfect" means here

* Samples are never resampled, filtered, or attenuated. For DSD the player only reorders
  bits and adds DoP marker bytes; for PCM it only shifts codes into a wider container, which
  scales every one of them by the same power of two.
* A file is played at its own rate or not at all. The device is set to the rate the recording
  wants, and a device that will not take that rate is reported rather than worked around.
* DSF stores DSD least-significant-bit first; those bytes are flipped to MSB-first because
  that is the order DoP defines. DSDIFF is already MSB-first and passes through untouched.
* Each 24-bit PCM frame carries an alternating `0x05`/`0xFA` marker and 16 DSD bits, so the
  DAC recognises the stream as DSD and bypasses its PCM path.
* The player claims the device exclusively (hog mode) and prefers a stream format the device
  advertises as non-mixable, which takes Core Audio's mixer out of the path and hands the
  render callback the device's own integer samples. `play` reports the transport it got:
  `integer` when that works, `float32` when the device only offers mixable formats. Float32
  still carries every 24-bit code exactly, as long as nothing applies gain, and the player
  warns about a sub-unity device volume in that case only.
* Because the callback is handed whatever the stream's virtual format happens to be, the
  player waits for that format to settle before creating the callback. Sampling it too early
  would mean writing float samples into an integer buffer, which is noise, not a subtle fault.
* Underruns and the end of a DSD track emit DSD silence (`0x69`), never PCM zero, so the DAC
  stays locked and does not pop. A PCM track emits zero, which is what silence is there.
* DST decoding is lossless by construction, and the decoder is exact: no filtering or
  dithering stands between a disc image and the DoP frames the DAC receives.

The device format, sample rate, mixing switch, and hog mode are all restored when playback
ends, along with the system output device: claiming a device exclusively makes macOS pick a
different default, and it does not put it back on its own.

The same teardown runs on `Ctrl-C`, on `SIGTERM`, and when the terminal goes away, so an
interrupted player never leaves a DAC claimed. A second `Ctrl-C` skips the closing silence
and exits at once, still handing the device back.

## Supported files

* DSF (`.dsf`), DSD64 through DSD512, up to 6 channels
* DSDIFF (`.dff`), uncompressed `DSD ` sound data
* FLAC (`.flac`), any sample rate the device offers, 16 or 24 bit, up to 8 channels
* SACD disc images (`.iso`), DSD64, DST-compressed or not

DST-compressed DSDIFF is not supported; the same compression inside a disc image is.

## Requirements

macOS, a DAC that accepts DoP or native DSD for DSD material (any output device will do for
PCM), and a stable Rust toolchain. Build with `cargo build --release`.
