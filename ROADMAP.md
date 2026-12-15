# Rust in Peace · macOS roadmap

The GUI already opens DSF, DSDIFF, FLAC, SACD images and cue sheets. Manual playlists, Finder drops, the live transport display, and native DSD256 on the Cayin RU7 are the starting point.

| Session | Model | Scope | Completion evidence |
| --- | --- | --- | --- |
| 1. Application functionality | Sol High | Embedded and local artwork, classical metadata, album actions, repeat and queue management, and idle playback-state restoration | Regression tests and a local Git checkpoint. Document the hardware checks and results. |
| 2. Playback engineering and reliability | Astra High | Phase 3 playback engineering is implemented. A compatible queue runs on one native USB or Core Audio stream. Includes failure cleanup, device recovery, continuity tests and transport diagnostics. | The six playback review findings have software fixes and regression coverage. The listener reported that the Phase 3 RU7 physical tests passed on December 14, 2026. |
| 3. User experience and macOS integration | Sol High | Refine the dark interface, standard and focus layouts, shortcuts, native controls, and window restoration. | Verify the everyday playlist and listening workflow and keyboard accessibility on macOS. |
| 4. Independent review and final validation | Astra High | Review architecture, correctness, regressions, and the Mac build as a whole. | Complete the test matrix, hardware sign-off, and a final local checkpoint. |

The session numbers above refer to the original four-session roadmap. Phase 2 is the saved application milestone and Phase 3 is playback engineering (roadmap session 2). Phase 4 (session 3) has started with the [approved branding](docs/BRANDING.md), app icon, About window and README. Broader interface refinement and independent review remain ahead.

The product is a manually managed, album-oriented player with bit-perfect output. Automatic library scanning, playlist import and export, missing-file recovery, a mini player, DriverKit, and custom system extensions are outside scope. Features such as album-aware shuffle are candidates for a later decision.
