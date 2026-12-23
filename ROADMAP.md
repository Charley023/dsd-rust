# Rust in Peace · macOS roadmap

Rust in Peace is a dedicated macOS DSD player for external DACs. Prioritize album-oriented classical listening, DSF purchases from NativeDSD.com, DSF extracted from personally owned SACDs and SACD ISO images including supported DST compression. Preserve bit-perfect native DSD and DoP, exact samples and gapless transitions.

Keep FLAC, CUE, DFF and general PCM working and run their regression suites every time. Limit work on those formats to necessary shared infrastructure or preventing regressions affecting DSD. Do not expand format support or add user-facing features during the freeze.

## Historical plan

The GUI already opens DSF, DSDIFF, FLAC, SACD images and cue sheets. Manual playlists, Finder drops, the live transport display, and native DSD256 on the Cayin RU7 are the starting point.

| Session | Model | Scope | Completion evidence |
| --- | --- | --- | --- |
| 1. Application functionality | Sol High | Embedded and local artwork, classical metadata, album actions, repeat and queue management, and idle playback-state restoration | Regression tests and a local Git checkpoint. Document the hardware checks and results. |
| 2. Playback engineering and reliability | Astra High | Phase 3 playback engineering is implemented. A compatible queue runs on one native USB or Core Audio stream. Includes failure cleanup, device recovery, continuity tests and transport diagnostics. | The six playback review findings have software fixes and regression coverage. The listener reported that the Phase 3 RU7 physical tests passed on December 14, 2026. |
| 3. User experience and macOS integration | Sol High | Phase 4 includes the approved identity, one listening window, inline signal path, system integration and standalone app. | The owner approved the build for GitHub on December 15, 2026. Software checks and short RU7 runs are recorded. See the [manual checks](docs/TESTING.md#phase-4-acceptance) for remaining coverage. |
| 4. Core Engine Audit and Hardening | Astra High | Phase 5 follows Phase 4 acceptance. Review the shared playback path, safety, correctness and reliability. | Phase 5 complete. See the quality review and subsequent checkpoints. |

The original roadmap sessions 1–4 correspond to product Phases 2–5. The owner signed off Phase 3 on December 14, 2026. See [development status](docs/DEVELOPMENT_STATUS.md) for milestones, [branding](docs/BRANDING.md) for the approved artwork and [signal path](docs/SIGNAL_PATH.md) for the worker snapshot and its limits.

Keep one unified, dark, album-oriented player with manual playlists and bit-perfect output. Focus mode, alternate playback windows, mini player, automatic scanning, playlist import/export, missing-file recovery, streaming services, DriverKit and custom system extensions are outside scope.
