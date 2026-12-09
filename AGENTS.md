# dsd-rust development

Develop the native macOS player on the `macos-gui` branch. Read [ROADMAP.md](ROADMAP.md) and [the development status](docs/DEVELOPMENT_STATUS.md) before starting work. Follow the scope of the active session.

## Product constraints

- Preserve bit-perfect audio. Keep DSD native or DoP according to the existing transport selection, and send FLAC PCM at its source rate and width. Use neither DSP nor resampling. Report unsupported formats and devices explicitly.
- Use manually curated playlists with album-oriented organization and a consistent dark appearance. Read media that the listener explicitly adds. Keep library scanning, playlist import and export, missing-file recovery, and a mini player outside the product scope.
- Restore session preferences and the playback position silently. Only an explicit playback action may acquire a DAC.
- Keep the SwiftUI frontend backed by the existing persistent Rust helper. Audio processing and device ownership belong in Rust. DriverKit and custom system extensions are outside this project.
- Preserve the shared CLI, TUI and SwiftUI playback path. Verify compatible transitions with the per-channel payload and DoP marker tests. Keep RU7 hardware acceptance separate from software continuity results.

## Working practices

- Inspect the working tree and read the relevant architecture notes before editing. Preserve user changes.
- Build with `./macos/build.sh`. Use `CARGO_TARGET_DIR=target/gui-build` for Rust tests and checks. Preserve the validated baseline executable at `target/release/dsd-rust`.
- Run the targeted checks in [TESTING.md](docs/TESTING.md) after each increment. Record hardware observations separately from automated tests. Include the recording format, DAC, and transport when reporting playback results.
- Record completed work, decisions, limitations, and handoff items in [DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md). Create a local Git checkpoint. Publishing to GitHub requires the user's approval.
