# Testing

Keep all build and test products under `target/gui-build`.

```sh
cargo fmt --all -- --check
CARGO_TARGET_DIR=target/gui-build cargo test --locked --offline
CARGO_TARGET_DIR=target/gui-build cargo clippy --locked --offline --all-targets --all-features -- -D warnings -A clippy::needless_range_loop
./macos/build.sh
tests/check-playlists.sh
codesign --verify --deep --strict 'target/gui-build/DSD Player.app'
shasum -a 256 target/release/dsd-rust
```

The existing SACD DST decoder triggers `clippy::needless_range_loop` in a strict run on Rust 1.100. Compare the baseline executable hash with the value in [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md). Use the GUI build's bundled helper when checking new behavior.

## Manual application and hardware checks

1. Launch the rebuilt DSD Player. Check that the window and file picker use dark appearance. Create a temporary playlist and drag in a tagged DSF album, a FLAC with artwork, a SACD image with a local cover, and a cue sheet if available. Verify titles and any composer, conductor, work, and movement tags the files actually carry. To check an older playlist, use **Refresh playlist metadata** from its menu.
2. Check that each album section displays the expected tracks in disc and track order. Select recordings with embedded artwork and local artwork, then a recording without artwork. Use the album menu to move one section, copy it to another playlist, and remove the copy. Confirm the original tracks and files are still available.
3. Select **Cayin RU7 Playback**. Set a comfortable hardware volume. Play a known stereo DSD256 track and check **DSD256 (11.2896 MHz)**, **native DSD · 352800 Hz · integer**, the RU7 display, and clean sound on both channels. Play a DSD64 track from a real SACD image and check **DoP · 176400 Hz**. For FLAC, check the displayed transport rate against the source.
4. With DSD256 playing, use **Play next** or **Play album next** and **Add to queue**. Check the queue order. Move an entry while the clock advances and confirm the current track continues. Verify that switching playlists keeps playback running. Use a short test track to check that **Repeat Track** restarts it, **Repeat Queue** wraps at the end, and **Off** stops at the end.
5. Play for at least 15 seconds, then pause and quit without first pressing Stop. Confirm the RU7 becomes available to macOS. Relaunch, confirm the playlist, output preference, repeat mode, and queue are restored, and verify the app remains stopped while another app can use the RU7. Close that app, press **Resume at …**, and confirm the player lands near the saved position with the expected carrier and clean audible output. The exact position depends on the source's seek granularity.
6. Press **Stop**, then verify the RU7 is available to macOS. Repeat with Quit during playback, and with a deliberate failed next-track open using a temporary test file. Exercise the CLI or TUI using the preserved executable only when the GUI is stopped.

Record the app revision, macOS version, DAC and file format, displayed carrier, and result. Treat what the UI reports, what the DAC displays, and what the listener hears as separate observations.
