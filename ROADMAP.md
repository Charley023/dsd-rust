# macOS DSD Player roadmap

The GUI already opens DSF, DSDIFF, FLAC, SACD images and cue sheets. Manual playlists, Finder drops, the live transport display, and native DSD256 on the Cayin RU7 are the starting point.

| Session | Model | Scope | Completion evidence |
| --- | --- | --- | --- |
| 1. Application functionality | Sol High | Embedded and local artwork, classical metadata, album actions, repeat and queue management, and idle playback-state restoration | Regression tests and a local Git checkpoint. Document the hardware checks and results. |
| 2. Playback engineering and reliability | Astra High | Investigate true gapless playback on compatible tracks. Address track transitions, device loss, DAC release, and playback diagnostics as needed. Review the existing USB claim and streaming path before changing it. | Run repeatable hardware coverage for the RU7 and relevant Core Audio formats. Establish exact criteria for a gapless transition. |
| 3. User experience and macOS integration | Sol High | Refine the dark interface, standard and focus layouts, shortcuts, native controls, and window restoration. | Verify the everyday playlist and listening workflow and keyboard accessibility on macOS. |
| 4. Independent review and final validation | Astra High | Review architecture, correctness, regressions, and the Mac build as a whole. | Complete the test matrix, hardware sign-off, and a final local checkpoint. |

The product is a manually managed, album-oriented player with bit-perfect output. Automatic library scanning, playlist import and export, missing-file recovery, a mini player, DriverKit, and custom system extensions are outside scope. Features such as album-aware shuffle are candidates for a later decision.
