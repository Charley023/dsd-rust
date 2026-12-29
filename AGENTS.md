# Rust in Peace development

Develop the native macOS player on the `main` branch. Read [ROADMAP.md](ROADMAP.md) and [the development status](docs/DEVELOPMENT_STATUS.md) before starting work. Follow the scope of the active session.

The owner approved the Phase 4 build for GitHub on December 15, 2026. Keep the [approved identity](docs/BRANDING.md) and the single primary listening window. Do not begin the Phase 5 core engine audit as part of interface work.

## Product constraints

Rust in Peace is a dedicated macOS DSD player for external DACs. Prioritize album-oriented classical listening, DSF purchases from NativeDSD.com, DSF extracted from personally owned SACDs and SACD ISO images including supported DST compression. Preserve bit-perfect native DSD and DoP, exact samples and gapless transitions.

Keep FLAC, CUE, DFF and general PCM working and run their regression suites every time. Limit work on those formats to necessary shared infrastructure or preventing regressions affecting DSD. Do not expand format support or add user-facing features during the freeze.

- Preserve bit-perfect audio. Keep DSD native or DoP according to the existing transport selection, and send FLAC PCM at its source rate and width. Use neither DSP nor resampling. Report unsupported formats and devices explicitly.
- Use manually curated playlists with album-oriented organization and a consistent dark appearance. Read media that the listener explicitly adds. Keep library scanning, playlist import and export, missing-file recovery, and a mini player outside the product scope.
- Restore session preferences and the playback position silently. Only an explicit playback action may acquire a DAC.
- Keep the SwiftUI frontend backed by the existing persistent Rust helper. Audio processing and device ownership belong in Rust. DriverKit and custom system extensions are outside this project.
- Preserve the shared CLI, TUI and SwiftUI playback path. Verify compatible transitions with the per-channel payload and DoP marker tests. Keep RU7 hardware acceptance separate from software continuity results.
- Keep the [signal path](docs/SIGNAL_PATH.md) read-only. Use the worker snapshot for active transport and ownership. Separate the selected preference, engineering invariants, test results and physical measurements.
- Route system actions through Player. File opening, system wake and session restoration must stay silent. Preserve the bundle ID, playlist store and logs.

## Working practices

- Inspect the working tree and read the relevant architecture notes before editing. Preserve user changes.
- Build with `./macos/build.sh`. Use `CARGO_TARGET_DIR=target/gui-build` for Rust tests and checks. Preserve the validated baseline executable at `target/release/dsd-rust`.
- Run the targeted checks in [TESTING.md](docs/TESTING.md) after each increment. Record hardware observations separately from automated tests. Include the recording format, DAC, and transport when reporting playback results.
- Record completed work, decisions, limitations, and handoff items in [DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md). Create a local Git checkpoint. Publishing to GitHub requires the user's approval.

## Commit attribution

For work that Charley023 develops with Codex, keep Charley023 as the primary author. For local commits, use `Charley023 <62004198+Charley023@users.noreply.github.com>` for that work. When publishing through GitHub, use the authenticated Charley023 account.

End each such commit message, including messages sent through GitHub tools, with the following trailer exactly once. Leave a blank line before the trailer block and preserve any other contributors’ trailers.

```text
Co-authored-by: Codex <noreply@openai.com>
```

Preserve the authorship of upstream and third-party contributions. Do not rewrite published history to add attribution.
