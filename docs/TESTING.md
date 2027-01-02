# Testing

Keep build products under `target/gui-build`. The standalone test uses a disposable copy outside the repository.

```sh
cargo fmt --all -- --check
CARGO_TARGET_DIR=target/gui-build cargo test --locked --offline
CARGO_TARGET_DIR=target/gui-build cargo test --locked --offline --release
CARGO_TARGET_DIR=target/gui-build cargo clippy --locked --offline --all-targets --all-features -- -D warnings
./macos/build.sh
tests/check-playlists.sh
tests/check-playlist-table.sh
tests/check-standalone.sh
codesign --verify --deep --strict 'target/gui-build/Rust in Peace.app'
shasum -a 256 target/release/dsd-rust
```

Compare the baseline executable hash with the value in [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md). Use the GUI build's bundled helper when checking new behavior.

## Build 26 hardening

The normal test suite exercises same-rate transport changes, mode changes on a stopped worker, alternate settings in different orders, relocated endpoints, malformed layouts, identity mismatches, optional clock validity, and simulated USB feedback and completions. The Swift checks cover playlist mutations and a local SACD thumbnail while embedded reads are queued. CI runs the offscreen playlist table test.

The listening hold below still applies. On an isolated bench, inspect `usb_clock` and `usb_start` in the handover log. Times for first submission, output completion and valid feedback are relative to worker dispatch. An absent feedback timestamp is expected for an output without a feedback pipe. Compare against an independent capture before drawing conclusions about the DAC. Build 26 changes `native_started` to follow transfer acknowledgement, so its timestamp has a different meaning from build 22.

## Build 24 playlist covers during playback

The offscreen check renders six initially uncached SACD thumbnails with simulated DoP playback and an unstarted helper. It samples the center of every image to distinguish the synthetic green artwork from the disc icon. The fixtures use shared, source-matched and single unlabelled pictures. The playlist checks also load embedded DSF artwork from a fresh cache during simulated playback and pause. Verify cache hits during a busy operation, deferral of new reads and idle-only artist refresh. These checks need no audio device.

## Build 23 format changes

The [listening hold](#build-22-handover-diagnostics) remains in effect. The offline tests exercise the one-second deadline before route selection, cancellation, elapsed idle time, format comparison, and output closure. A synthetic stereo DSD64 sequence crosses SACD ISO (DST) → DSF → SACD ISO at both 16 and 32 bits per carrier word. It checks each channel bit and the position of each track change.

For isolated bench validation only, compare DSD64 ↔ DSD512 and DSD256 → DSD64, both by direct replacement and by natural advancement. Include a native-to-native rate change on a device that supports two such rates. Check successful release before setup, at least 1,000,000 µs elapsed at an uncancelled `format_change_wait_end`, and a fresh claim for changed native formats. A Stop during the wait must prevent startup. A matching ISO/DSF queue should retain the stream ID without a format wait. Measure physical output separately.

## Build 22 handover diagnostics

**Use DoP only on the DC-Elite.** Switching to native DSD512 can produce harsh output. This guidance supersedes older listening instructions for that path. Keep native transition tests on an isolated bench.

For further investigation, verify a known synthetic payload offline. Instrument the native interface setting, clock readback and validity where available, first feedback, first submission and first completion. Reserve physical validation for an isolated bench with headphones, speakers and amplifiers disconnected. Correlate the USB payload with independent, suitably attenuated electrical capture. Compare idle starts, direct switches and explicit stops in both directions. A clean host trace alone cannot clear the hold.

Use **Help → Show Diagnostic Logs in Finder**. Compare `DSD-Handover-*.log` and matching playback reports by PID, UTC origin and sequence. Check for `native_held=true` on direct replacement, `stop_requested` on the control, and a new HAL device ID after handback when applicable. Compare the intervals from `usb_handback_end` to `hal_rediscovered` and `AudioDeviceStart_begin`. The first successful poll bounds the rediscovery time. Check the requested and observed clocks, exclusive owner, each start status and `call_us`, and the post-close snapshot. Check the dropped-event count before drawing conclusions. The USB acquisition filename records save time and cannot date handback.

The isolated lifecycle test injects a blocked start, rollback, a successful retry and Stop with a simulated callback. Separate tests cover numeric log rotation, bounded retention and DSD clock arithmetic. No physical DAC is needed for those checks.

## Build 21 playlist table

Run the table test in a macOS window session after building. It opens an offscreen player window with a disposable store and synthetic entries. It checks automatic heights, the absence of group queries, expansion, partial heading and track offsets, resizing, selection, keyboard editing, menu actions, queue changes, album dragging and switching playlists. It fails if the log contains the AppKit reentrancy diagnostic. The separate [comparison probe](PLAYLIST_LAYOUT.md) deliberately triggers that diagnostic.

On a normal desktop, repeat Expand All and Collapse All with the list scrolled partway down. Check long titles, continuous resizing, Command-click and Shift-click across albums, double-click playback from a track, scroll during playback, and drag a folder onto the tracks. Use VoiceOver to check track selection, disclosure, the album action menu and a single accessible playing heading. Repeat on the oldest supported macOS before claiming cross-version coverage.

## Build 20 playlist header

1. Expand a long album between two others. Start a track below the fold. Scroll down until the playing heading reaches the playlist top. Verify one opaque header stays there while the tracks and later albums scroll beneath it.
2. Pause and resume. Scroll back up to earlier albums and verify that the header rejoins its original position. Confirm no jump or change in playlist order. Select and collapse the album from the pinned header and try its action menu.
3. Start playback with the album heading already above the viewport. Switch the queue to a different album and verify that only the playing album can pin. Switch to an unrelated playlist and then back. Stop playback and verify the regular scrolling list.

## Build 18 acceptance

Use the actual transport shown in Signal path. Record the model, macOS version, source, carrier or word rate, stream ID, joins, underruns and any audible interruption. A DAC rate indicator confirms lock only. Only a captured, decoded digital stream can establish the bits sent by the hardware.

1. With a stereo DSD256 DSF on Cayin RU7 (native, 352800 Hz words) and a stereo DSD512 DSF on iBasso DC-Elite (native, 705600 Hz words), play consecutive compatible movements untouched as a control. Repeat with Play Next during the final second, a paused edit, two successive edits, repeat changes and seeking. Check for replay, a missing passage, a silent gap or a wrong track. If the old successor has already entered USB transfers, expect insertion after that occurrence. Repeat with a duplicate queue entry.
2. Play stereo DSD64 SACD/DST on DoP at 176400 Hz and a supported DSF on DoP. Verify a join and seek, then stop and play in another application. Confirm a busy output is respected. During exclusive playback, manually select a different default output and verify Stop preserves that choice.
3. Confirm launch, device connection and wake stay silent. Check Stop, Quit, unplug, reconnect and explicit retry during playback and pause. With both DACs present, verify that the selected physical device acquires playback and the other stays available.
4. On external and internal storage, compare the same DSF with and without large cover art. Measure time from Play to first audio for a fresh open and a saved position. After a 60-second pause observe resume, peak read time and minimum ring depth. Distinguish a sleeping drive from a warm-cache run.
5. Drop an album with a DSD64 01.dsf, a DSD128 Disc2/01.dsf and a parent CUE naming only Disc2/01.dsf. Expect one occurrence of each rate. Selecting the parent DSF alone must return DSD64.

## Recursive folder import

Drop a parent folder containing only subfolders, including a multi-disc album and a deep folder with DSF, SACD ISO, DFF, FLAC or CUE files. Repeat on an empty playlist with Add folder. Verify the same album ordering and track counts. Include the parent, child and a track together and verify a single occurrence of each logical track. Try a directory symlink loop, a hidden file, a damaged ISO and an empty tree. Confirm valid siblings survive, an empty selection leaves the playlist intact, and import ends without starting playback. Check the import indicator clears after success and failure.

## Metadata editing

Open the first, middle and last editable tracks in an album with neighboring albums. Check disabled boundary buttons, the position counter and navigation in both directions. Test a one-track album, a reordered album and an SACD image. With unsaved edits try Keep editing, Discard and move, and Save and move on disposable tracks. Check that a failed save keeps the draft and a changed grouping never takes the editor across album headings. Verify that selection and playback stay independent. With a pre-build-15 playlist, expand a multi-artist DSF album while idle and check that playlist and queue credits refresh on visible tracks.

For artist consistency, use a disposable album with two performers, different spellings across tracks and mirrored standard and custom album artist tags. Confirm one row per performer, add and remove a name, and check Copy from Artist. Conflicting tags should show each source and a Use button. Verify the album count includes each matching DSF once and excludes same-title recordings in other folders. Check both underlying tags, unrelated frames and the audio payload after saving. Also test applying an already correct value across the album and cancelling a draft.

1. Use disposable copies and keep a separate backup. With playback stopped, select a DSF, click the pencil next to Recording details and cancel a draft. Confirm the file is unchanged. Repeat while paused and check that editing is disabled.
2. Save a Unicode title, arranger, track number and JPEG or PNG front cover on a test copy. Inspect the result in another reader and compare the audio chunk with the original. Confirm the existing playlist, another playlist containing the same track, and a detached queue all show the edit. Check Finder tags and permissions on the target volume.
3. Change only album-level fields on a multi-file album. Check the confirmation count, per-file progress and remaining track-specific values. Test a stale source and insufficient space using a disposable volume. Each completed file stays saved if the batch stops.
4. Edit one track on an SACD image. Refresh, restart, reimport, then restore the original metadata. Check another track and the source image for changes. Verify no DAC claim during editing. Record any later listening test separately with format, DAC and transport.

## Phase 4 acceptance

The automated Swift checks use a real idle helper, temporary stores and scripted playback snapshots. They cover the inspector request sequence, metadata across a simulated join, DSD and PCM displays, stale remote actions, Finder imports, sleep token lifetime, Stop and failure cleanup. The standalone script checks signature, resources, system-only dependencies and an idle helper round trip. It does not open the GUI or play audio.

### Local application and usability

1. Quit all copies. Copy the whole new app outside the repository, then launch from Finder. Check the icon, app name and About panel, saved playlists, queue, output and bookmark. Confirm silent idle and a disabled Stop. Use a disposable playlist for changes.
2. Choose Finder → Open With → Rust in Peace on a DSF, FLAC or cue sheet while running, then while quit. Confirm only the requested recordings appear, with no playback or default-player change. Try a file with a multilingual name. Verify that a non-SACD ISO produces an explicit error.
3. Check a long title, embedded cover, sidecar cover and missing cover. Zoom, restore and narrow the window. Switch quickly between albums. Check the cover beside the title, details below, scrolling and access to controls. Relaunch to check frame and inspector restoration. Type a space in a playlist name. Confirm it enters text.
4. Drag collapsed and expanded albums, expand or collapse all, batch-select tracks and check sorting and queue actions. Double-click an album, browse a different playlist and check the playing track and independent queue remain identifiable. Test Repeat and restoring a saved position after relaunch.

### Cayin RU7 and macOS controls

1. With a comfortable hardware volume, confirm the RU7 remains available to another player during launch, connection and idle inspector use. Stop that player before the listening checks. Select the RU7.
2. Play two consecutive compatible DSD256 DSF tracks. Press **⌘I** and expand **Engineering diagnostics**. Expect **11289600 Hz source**, **native DSD**, **352800 Hz word rate**, 32-bit USB packing and the acquired device. Record stream ID, joins and underrun frames. The measured claim time can vary. USB queued audio includes transfers in flight.
3. Toggle the inspector repeatedly, scroll the playlist, resize and let the display sleep and wake. Check uninterrupted listening, a running clock, correct cover and unchanged stream ID. Let the next track begin naturally. Confirm title, elapsed and artwork advance, the ID stays and joins increase. Listen for gaps and check the RU7 panel. Use the [cue reference below](#phase-3--cayin-ru7-acceptance) for a controlled seam.
4. Repeat with DSD64 DSF or SACD. Expect **2822400 Hz source**, **DoP**, **176400 Hz carrier** and Core Audio. Compare **Help → Copy Playback Diagnostics** with the panel. An unconfirmed mixing switch does not establish active mixing. Check FLAC at a known rate and bit depth, including a CUE if available. Expect original PCM rate and precision. Check a natural change between incompatible formats starts a new stream and updates all readings.
5. Try Space, **⌘← / ⌘→**, **⌥⌘← / ⌥⌘→**, scrub, Dock controls, media keys and system Now Playing. Verify duration, artist, cover, position after a seek and paused state. Check media keys with another player after Stop. No idle remote command should start Rust in Peace.
6. Inspect `pmset -g assertions` during playback, Pause and Stop. Check the player’s idle-system assertion exists only while playing. Let the display sleep during a longer listen. Request system sleep explicitly and confirm no automatic restart after wake. Test **⌘.** during startup and **⌘Q** while playing.
7. Unplug during playback and while paused, then reconnect. Confirm the error, cleared live readings and system metadata, no automatic restart, and a fresh explicit retry. Check **×** dismisses the banner. After ordinary Stop and Quit, try Apple Music and Pine Player Pro separately. Confirm ownership returns and no new playback error appears.

Record source, transport and rate, stream ID before and after, joins, underrun frames, software errors, RU7 indication and listening observations separately. Compare with [signal path definitions](SIGNAL_PATH.md). Owner sign-off follows these checks.

## Branding and upgrades

1. Quit the previous DSD Player before opening `target/gui-build/Rust in Peace.app`. Check the Finder and Dock icon against the [approved artwork](BRANDING.md).
2. Verify the window and app menu say **Rust in Peace**. Check that the saved playlists, output choice if available, queue and resume position appear without starting playback.
3. Open **Rust in Peace → About Rust in Peace**. Check the silver waveform, name, tagline and descriptor. Close and reopen the panel. The main window should stay available and the transport should remain unchanged.
4. Check that **Help → Show Diagnostic Logs in Finder** still opens the original DSD Player log directory.

## Native DSD pause and refill diagnostics

The offline `native_resume_covers_the_measured_file_stall_and_preserves_payload` test withholds reads for the measured 965.031 ms rounded up to 968 ms. It checks that a full 500 ms ring reports the deficit, that a full default ring stays continuous and that the first frame after wrap follows the original payload exactly. Buffer sizing tests compare startup and seek thresholds across four carrier rates.

1. Use a stereo DSD512 DSF on the iBasso DC-Elite. Confirm native DSD at 705600 Hz with a ring capacity of 1,058,400 frames in the signal path. Use a fresh stream, play to about 0:55, pause for 60 seconds, resume and allow several seconds of playback. Record any audible gap and its local time. Intentional pause silence should leave the underrun counter unchanged.
2. If the warning appears, wait at least two seconds after the counter stops increasing. Open **Help → Show Diagnostic Logs in Finder**. Keep the first snapshot and summary in the newest underrun report together. Compare `pause_ms`, `resume_utc`, ring occupancy, sample delay, in-progress read, peak source/file read and peak time outside reads. Check the episode delta against the change in the visible stream total. Stop during recovery should still finalize an open report. A clean run produces no underrun report.
3. To compare storage, repeat with a byte-identical temporary copy on the internal SSD, holding the DAC, transport, passage, pause duration and starting conditions fixed. Repeat in reverse order. Record the actual device results separately from software tests. Avoid accessing the external drive during the pause. Do not change sleep settings or purge caches.
4. Check a fresh start, seek while playing and paused, a compatible gapless transition, Stop and Quit. Verify there is no extra wait for the entire 1.5 seconds to fill. Repeat with the RU7 at a supported native rate when available. For a separate DoP or PCM control, expect the previous Core Audio queue capacity.

## Automatic diagnostics

The Rust tests exercise error reports, permissions, retention, panic capture, grouped underruns, clean shutdown, managed EOF, concurrent sessions and recovery after a killed helper. The Swift checks use a disposable helper that kills only itself and a missing helper executable. These fixtures write to temporary folders.

1. Open the rebuilt app and choose **Help → Show Diagnostic Logs in Finder**. Check the newest report time. A live `.pending` file is expected. Quit normally and verify the pending file disappears without creating a failure report.
2. Add a disposable copy of a recording to a test playlist, then rename the copy in Finder. Press Play on that entry. Check the newest `.log` for the file name, attempted device, time and error. Click **×** at the right of the error message. Confirm the banner disappears and the log remains. Press Play again and verify the error reappears. Restore the name. This check fails before audio output begins.
3. During the RU7 unplug test below, compare the newest report with the source and transport shown before unplugging. Look for the last known track, device, carrier, queue and underrun counts, and failure reason. Confirm a subsequent clean Quit leaves the report intact.
4. If an unexpected exit occurs, reopen the player and check for a recovered report. For native crash details also check macOS DiagnosticReports for the same time and process. Review any paths or device identifiers before sharing.
5. With the RU7 disconnected, try the Schubert SACD track on the built-in output and dismiss the missing-DAC error. Repeat once to confirm a new failure still appears, then dismiss it. Connect the RU7 and start a different track, such as Bin Hu's DSD256 DSF. Check that the old banner stays hidden while the queue changes and the clock advances on native DSD at 352800 Hz. The original reports should remain available.

## DSD mode selector

1. In build 25 or later, check **Automatic**, **DoP only** and **Native only** at the minimum window width. Open the help beside **Experimental**. The mode stays locked during startup, playback and pause. Help remains available during steady playback and pause.
2. Verify that stores with the old switch off restore DoP only. On or absent restores Automatic. Save and reopen each mode. Selecting a mode or restoring it must issue no playback command.
3. Use the scripted Swift checks and offline Rust tests to verify automatic selection, explicit mode requests, same-worker policy changes and preservation of the release deadline, PCM independence and both unsupported and advertised DoP rates. The simulated USB schedule includes native DSD64, DSD128, DSD256 and DSD512.
4. Keep the [DC-Elite listening hold](#build-22-handover-diagnostics). For isolated bench checks, compare the requested mode with the actual signal path and independently verify the output. Native DSD64 on a compatible DAC uses an 88,200 Hz word clock, compared with 176,400 Hz over DoP. Verify refusal without fallback when the chosen method is unavailable.

## Native USB deadline regression

1. Quit the old app and open the rebuilt Rust in Peace. Select Cayin RU7 Playback. Use **Resume at 1:58** if still available, or start track 4 of the same album. Confirm stereo DSD256 and native DSD at 352800 Hz.
2. Let the display turn off during playback while the Mac stays awake, then wake the display. Repeat three times without pausing playback. Note the local times, sound, RU7 indication and underrun counter. Check that the elapsed time keeps advancing and no new error report appears.
3. Play the album for at least 20 minutes, including a natural transition. Check pause, seek, resume, Stop and handoff to another player. Up to 256 ms of submitted audio can still play after a manual control change. Compare pause, resume, seek and double-click response with 0.1.6. Repeat with the DC-Elite using a native stereo DSD512 DSF at 705600 Hz.
4. If another deadline is missed, save the newest report from **Help → Show Diagnostic Logs in Finder**. Verify `window_ms=256` and compare `next_output_frame` with `bus_frame` sampled after the error. Note `last_completion_gap_us`, `feedback_rejections` and `feedback_updates`. Record any display or device changes. Playback should remain stopped until explicitly restarted.

## Manual application and hardware checks

1. Launch the rebuilt Rust in Peace. Check that the window and file picker use dark appearance. Create a temporary playlist and drag in a tagged DSF album, a FLAC with artwork, a SACD image with a local cover, and a cue sheet if available. Verify titles and any composer, conductor, work, and movement tags the files actually carry. To check an older playlist, use **Refresh playlist metadata** from its menu.
2. Check that each album section displays the expected tracks in disc and track order. Select recordings with embedded artwork and local artwork, then a recording without artwork. While playback advances, hover over **Move Album to Playlist** for several seconds. Check the submenu stays open and excludes the current playlist. Move one section and confirm it appears once at the end of the destination in the original order, disappears from the source and stays moved after relaunch. Check the files remain in place. Move the playing album and check the current queue keeps playing. Check that a single playlist disables the move action and that the track context menu still copies.
3. Select **Cayin RU7 Playback**. Set a comfortable hardware volume. Play a known stereo DSD256 track and check **DSD256 (11.2896 MHz)**, **native DSD · 352800 Hz · integer**, the RU7 display, and clean sound on both channels. Play a DSD64 track from a real SACD image and check **DoP · 176400 Hz**. For FLAC, check the displayed transport rate against the source.
4. With DSD256 playing, use **Play next** or **Play album next** and **Add to queue**. Check the queue order. Move an entry while the clock advances and confirm the current track continues. Verify that switching playlists keeps playback running. Use a short test track to check that **Repeat Track** restarts it, **Repeat Queue** wraps at the end, and **Off** stops at the end.
5. Play for at least 15 seconds, then pause and quit without first pressing Stop. Confirm the RU7 becomes available to macOS. Relaunch, confirm the playlist, output preference, repeat mode, and queue are restored, and verify the app remains stopped while another app can use the RU7. Close that app, press **Resume at …**, and confirm the player lands near the saved position with the expected carrier and clean audible output. The exact position depends on the source's seek granularity.
6. Press **Stop**, then verify the RU7 is available to macOS. Repeat with Quit during playback, and with a deliberate failed next-track open using a temporary test file. Exercise the CLI or TUI using the preserved executable only when the GUI is stopped.

Record the app revision, macOS version, DAC and file format, displayed carrier, and result. Treat what the UI reports, what the DAC displays, and what the listener hears as separate observations.

## Album controls and diagnostics

1. With several albums visible, collapse one with its chevron. Click **Collapse all albums** to the right of the playlist menu. Confirm every album is closed, hidden tracks are deselected, and the playlist, queue and playback are unchanged. Click **Expand all albums**. Verify the tracks return. Check that other playlists keep their own disclosure state.
2. While a different album is playing, double-click a collapsed album title. Check that the first track starts and **Queue** contains only that section in playlist order. Repeat with an expanded title. Confirm the chevron and menu still work independently and a track double-click starts at that track.
3. During playback check that the details pane has no diagnostics button. Choose **Help → Copy Playback Diagnostics**, paste into a text editor and check the source and carrier. Verify **Show Diagnostic Logs in Finder** is still available in Help.

## Reordering albums

To reorder entire playlists, use the menu beside the playlist picker. With one playlist, verify **Reorder Playlists…** is disabled. With three, drag the last row to the top, then cancel and confirm the original order. Reopen, use Up and Down, check the end buttons, save and relaunch. Check the picker, Move Album to Playlist and Copy to playlist. Verify that the selected playlist, its track order, the active track and queue are unchanged.

Open a saved playlist with several albums. Expect closed headings even if the previous session ended with albums open. Confirm that Delete and minus cannot remove a hidden selection. Click a title once, then use the arrows to move the entire section in both directions. Check the boundary buttons, try another album during playback and verify that the speaker icon stays with the current recording. Expand an album, select a track and verify the arrows return to track editing.

1. In a test playlist with three or more albums, collapse one. Drag its title above the first heading, then below the last row. Verify the insertion line and the resulting order. Drop over an expanded album's tracks and check that the moved section follows the entire target album.
2. Check that track order, multi-selection and disclosure states survive the move. Collapse all albums, reorder and expand again. No hidden tracks should become selected by the move. Relaunch and verify the saved order.
3. On a long playlist, hold a title near the top and bottom edges to scroll. Cancel once with Escape and once by releasing outside the list. Neither should save a move. Check Finder imports, album menus, chevrons and double-click playback.
4. Start a linked queue with Play and move the playing album. Verify the current track stays active and the queue reflects the new order. Double-click an album to create an independent queue and confirm subsequent playlist moves leave that queue unchanged.

## Playlist selection and automatic outputs

1. Use a temporary playlist with several tracks from one album and two copies of one track. Right-click one copy and choose **Remove track from playlist**. Verify the other copy remains and the source file still opens.
2. Command-click nonadjacent tracks and Shift-click a range. Check the selection count. Move the selection up and down, copy it to a second playlist, then choose **Add to queue**. Check the order in each destination. Use Delete or minus to remove the selection and relaunch to confirm the edit persisted.
3. Start a linked queue with Play. Remove two upcoming tracks and confirm playback continues. Remove the playing entry and confirm the player stops. Repeat with a separate album queue and verify playlist edits leave it intact.
4. With the player idle, connect the RU7 and check that **Output** selects it automatically. Unplug it and compare the selection to the macOS default in Sound settings. Reconnect and verify selection returns to the RU7 while playback stays stopped.
5. Play DSD256 on the RU7 using native USB. Check that the picker retains the RU7 while it is claimed. Connect another output and confirm **Next output** names it while **Device** still shows the RU7. Stop and verify that the returning RU7 leaves the new selection in place. Press Play with a compatible recording to use the new device.

## Phase 3 · Cayin RU7 acceptance

Use the release app built by `./macos/build.sh`. The preserved CLI at `target/release/dsd-rust` is the earlier reference. For Phase 3 CLI and TUI checks use `target/gui-build/release/dsd-rust`.

1. **Establish an audible reference.** Choose a stereo DSD256 DSF with continuous music through 0:30 and 1:00. Listen to those passages in the original file. To make repeatable boundaries without editing the audio, create an empty temporary folder, link the DSF there as `reference.dsf`, and save the text below as `seams.cue` beside it. Use a source longer than one minute. Import the cue file explicitly into a test playlist. The original file remains available for a direct comparison.

   ```text
   TITLE "RU7 continuity check"
   FILE "reference.dsf" WAVE
     TRACK 01 AUDIO
       TITLE "Start"
       INDEX 01 00:00:00
     TRACK 02 AUDIO
       TITLE "First join"
       INDEX 01 00:30:00
     TRACK 03 AUDIO
       TITLE "Second join"
       INDEX 01 01:00:00
   ```

2. **Check idle ownership.** Connect the RU7 and play a familiar passage through it in Apple Music. Launch Rust in Peace with its saved queue. Refresh outputs. Apple Music should continue and Rust in Peace should stay stopped. Pause the other app, select the RU7 in Rust in Peace, and set a comfortable hardware volume.
3. **Check native continuity.** Double-click the first cue track with Repeat Off. Let it play *naturally* across both boundaries. Expect the GUI to advance once at each index, elapsed time to restart, the RU7 to retain signal lock, and the sound to match the reference without an extra tick, mute or repeated attack. Within track 3, choose **Help → Copy Playback Diagnostics**. Expect `source_hz = 11289600`, `carrier = native DSD`, `carrier_hz = 352800`, `continuous_transitions = 2` and `underrun_frames = 0`. Repeat the run three times. Record the panel indication actually visible on your RU7.
4. **Check DoP separately.** Repeat step 3 with a DSD64 DSF and the same cue boundaries, or use consecutive movements from a DSD64 SACD image with a known continuous passage. Expect `source_hz = 2822400`, `carrier = DoP`, `carrier_hz = 176400`, an increasing transition count and zero underruns. A silence already on the recording also plays in the continuous stream.
5. **Exercise controls.** On each transport pause for five seconds, resume, scrub backward and forward, and skip a track. Switch between Repeat Track, Repeat Queue and Off. Check a natural wrap, a duplicate queue entry, Play Next, moving a pending entry and removing the active occurrence. Check the next audible movement against the displayed title. A manual seek or skip is an intentional discontinuity. Stop and confirm that Resume is cleared.
6. **Change format.** Queue DSD256 → DSD64 → FLAC at a known source rate → DSD256. Use the queue view to verify the order. Allow a relock on each format change. Check the source and carrier before and after each transition, clean output on both channels, and an explicit error for unsupported media. No track should play at a substituted source rate.
7. **Check release and fault recovery.** For native and DoP individually, try Stop, Quit during playback, and unplugging while playing and while paused. After unplugging, expect stopped state and an error once the watchdog and teardown finish. Reconnect and refresh outputs. Wait at least five seconds and confirm the app stays idle. Try playback through Apple Music and then Pine Player Pro, quitting or stopping one before using the other. Use explicit Play or Resume to reclaim the RU7. Repeat three acquire/Stop cycles and at least one unplug/reconnect cycle on each transport.
8. **Fail a transition deliberately.** Import two disposable file references. Before starting, rename the *second test copy* so it cannot be opened. Play the first through its end. Expect its audio to finish, a file-specific error, stopped state, and the RU7 available to another player. Restore the test filename. For an acquisition conflict, try exclusive playback while another player has exclusive access and record the actual result and error. Run a final ten-minute DSD256 queue and copy diagnostics during the last movement.
9. **Interrupt acquisition.** On the rebuilt app, start DSD256 and immediately press the transport **Stop** button while the status reads **Starting…**. Verify stopped state and try the RU7 in Apple Music. Repeat and use ⌘Q during startup, then try Pine Player Pro. Relaunch and check the app stays idle. If startup finishes before you act, record it as an ordinary Stop or Quit and retry. Record any handback warning verbatim.
10. **Check a long FLAC cue.** If available, choose a stereo FLAC album without a seek table and a cue boundary late in the file. Start playback in the preceding movement, let it advance naturally, and compare the sound to the passage in the unsplit file. Check the original sample rate, an incremented transition count and zero underrun frames.

Record revision, macOS version, connection path, source file and format, queue action, copied diagnostics, RU7 panel reading, audible result and whether each other app could play. Mark subjective listening, host counters and any independent digital capture separately. Only a digital capture with payload comparison can extend the automated bit-level result to the physical output.

## Phase 5 first-pass regressions

Run the commands above in an isolated checkout to keep the accepted app in place. The new tests use synthetic recordings, temporary playlist stores and a scripted helper. Never route a damaged fixture to an output device.

- **DST** — The three files in the table each contain one compressed stereo DSD64 frame from a separate integer interval encoder. The predictor has one coefficient of −1, the channels share a table with two equal probabilities, and the initial coded bit is one. For one-based sample number *n*, each channel's original bit is the parity of *n − floor(n / period)*. The Rust test calculates that value directly for every bit. The fixtures exercise five, eleven and seventeen trailing lookahead bits respectively. The last fixture uses the shortest whole-byte prefix whose zero extension falls inside the final coding interval. Test short headers, an out-of-range seed, half packets and removal of the last one, two or three bytes. The one-sector ISO tests in `src/sequence.rs` check that damaged packets yield no payload and verify both channels after a 32-sample seek and across a gapless join at both 16- and 32-bit carrier widths.
- **DSF** — Missing planes at the declared data end, ID3 offset, declared file end and physical EOF must fail before copying a block. Seek to a 77-sample tail in both bit orders and distinguish omitted padding from a missing byte.
- **FLAC** — Mutate only STREAMINFO on the existing ramps. The decoder must preserve any valid prefix and publish none of the conflicting block. Generated CRC-valid left/side frames also check signed extrema, inherited and explicit sample rates and reconstructed samples beyond source precision.
- **Queue** — The Swift checks force a write failure, reject a deletion and a subsequent play request, then permit a retry. Inspect the persisted link before validation, the full queue command, the start index, the selected occurrence and a stale relaunch with duplicate paths.

| DST fixture | Left period | Right period | Zero probability | Bytes |
| --- | ---: | ---: | ---: | ---: |
| \`stereo-predictor.dst\` | 1,009 | 2,017 | 1/256 | 114 |
| \`stereo-predictor-2.dst\` | 137 | 331 | 3/256 | 474 |
| `stereo-termination.dst` | 72 | 167 | 12/256 | 1,052 |

As an independent fixture check, decode each compressed packet with FFmpeg's DST decoder and decode the byte-interleaved MSB-first original with its DSD decoder. Compare the resulting stereo float samples in the same order. The two original predictor fixtures received this offline comparison. The permanent tests require no FFmpeg installation and compare the Rust decoder's DSD bits directly.

**SACD playback check.** With the DC-Elite selected, start track 1 of the Czech Music ISO and allow playback to advance to track 2. Also start track 2 directly, seek back to the beginning and pause and resume. Check both tracks beyond the first ten seconds, including disc frames 153 and 67,635. Confirm stereo DSD64 via DoP at 176,400 Hz, uninterrupted playback, correct track positions and no new DST errors. Keep this hardware check separate from the offline per-channel comparison with the DSFs.

## Native startup and failure reporting

Run the full suites above. For focused coverage use `cargo test --locked --offline offline_deadline` with the same target directory. The in-memory interface exercises the real startup path without opening a DAC. A simulated 12.048 ms delay advances frame 53,505,660 to 53,505,672 before the first write. Expect all 64 output requests to start at 53,505,682 and successive four-frame offsets. Verify failed clock reads, feedback rejection and operation without feedback as well.

The December 28 replay uses the last 22 write return times relative to the rejected frame, anchored to the bus sample taken just after the error. It models evaluation at write return. At both carrier rates expect −4.993 ms with the historical 32 slots and +123.007 ms with 64 slots, then consecutive catch-up and no reader underrun. Adding 128 ms to the last delay must still stop the stream. These are simulated margins. The model does not run IOKit or reproduce thread scheduling.

On hardware, use ordinary recordings. Confirm ten explicit Stop and Play cycles on DC-Elite native DSD512 and RU7 native DSD256, including a start after the display wakes. Confirm actual progress, a natural compatible transition and device return on Stop. Check DC-Elite DoP256 separately. Record elapsed listening time for long native runs. If a stream fails, inspect the latest local playback report for the timing header. Track startup and mid-playback interruptions separately.
