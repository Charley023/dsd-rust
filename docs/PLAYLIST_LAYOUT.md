# Expand All and the AppKit reentrancy warning

Investigation on December 31, 2026. The original investigation used build 20. Build 21 adopts the dedicated table described below. The local reference is 0.1.9 build 20 at `8b95f07`. Tests used macOS 27.3.1, offscreen windows, synthetic playlist entries and simulated transport. No DAC or listener files were involved.

## Findings

In the reference app, Expand All logged the NSTableView delegate warning while stopped, before any scrolling. It also occurred in build 19 and in a plain SwiftUI list with two headings and one child each. Flattening the list, removing selection and artwork, suppressing animation, changing list style and deferring the entire action did not solve it. An explicit stable ID on the heading helped one reduced example but failed in the player. Keep the existing album and recording identities.

AppKit alone can reproduce the problem. In an instrumented NSOutlineView, callback stacks around the warning showed AppKit trying to keep the top row stable after inserting children. Estimating the row spans led to group spacing queries. Adjusting the spans caused another table height calculation and another group query while layout was still in progress. This establishes a framework-level trigger. It does not identify the exact check inside Apple's code or prove every occurrence has the same cause.

The player's SwiftUI List uses an outline delegate that implements the optional group-item query and enables automatic heights on the tested system. Two factors mattered independently in the AppKit probe. Even an always-false group query triggered the warning. Without that query, enabling automatic heights before attaching the delegate and data source also triggered it. Setup order is an observed sensitivity, not a documented AppKit guarantee.

## Repeat the AppKit comparison

Run on a Mac with a window session. This probe intentionally exercises warning cases. It does not run as part of regular audio tests.

```sh
build=target/gui-build
mkdir -p "$build"
swiftc -swift-version 5 -parse-as-library -module-cache-path "$build/swift-cache" \
  tests/PlaylistLayoutProbe.swift -o "$build/PlaylistLayoutProbe"
for mode in control heights-first group measured; do
  "$build/PlaylistLayoutProbe" "$mode" > "$build/probe-$mode.log" 2>&1 || exit 1
  printf '%s ' "$mode"
  awk '/reentrant operation/ { n++ } END { print n+0 }' "$build/probe-$mode.log"
done
```

| Case | Setup | Warnings in three expansion cycles |
| --- | --- | ---: |
| control | Delegate and data source first, automatic heights, ordinary rows | 0 |
| heights-first | Automatic heights first, same ordinary rows | 3 |
| group | Control with an optional group query returning false | 3 |
| measured | Group query with variable heights measured outside the table | 0 |

All four cases kept the selected album and produced 17-point headings and 51-point wrapped rows. Counting warnings is separate from checking those invariants. Results may change across OS versions.

## Player prototypes

These were temporary UI experiments using the real SwiftUI heading and track views. The independent AppKit reproduction is checked in alongside the build 21 integration test.

- **Adopted in build 21.** Own just the playlist NSTableView. Attach its delegate and data source first, omit the optional group-row callback, then enable automatic heights. Use ordinary heading rows with the existing controls and pin overlay. Compute the visible rows using stable album and track occurrence IDs. Apply insertions and removals in one batch. Remember the top visible album ID and restore its heading after the batch. Avoid replacing a delegate owned by SwiftUI.
- **Fallback.** Use that same table with explicit variable heights. Measure off-table before updates and make the height callback a cache lookup. A test using detached hosting views took about 22 ms for 72 tracks and 160–195 ms for 576 on first measurement in unoptimized runs. This excludes the rest of the UI update. A production cache would need invalidation for width, font, metadata and playback indicators, plus tests for much larger playlists.
- **Two-stage SwiftUI update.** Expanding the last album first and the rest after SwiftUI applied that change avoided the warning in these runs. It exposed an intermediate state and kept the pixel offset when the list grew. In the scrolled 32-album test the first visible album changed from index 11 to 1. A single delayed dispatch was insufficient. This approach depends on update timing.

The preferred prototype produced zero reentrancy warnings across six cycles in two player scenarios plus five cycles each with 2 albums and 2 tracks, 4 and 72, 32 and 576, and the same large list scrolled partway down. The tests exercised multi-selection, clearing hidden selections, long titles, the playback pin, pause, reverse scrolling and stopping. The scrolled test retained album index 11 through five cycles. It aligned the heading to the top and did not preserve the exact fractional scroll offset.

## Build 21

The [playlist table](../macos/PlaylistTable.swift) now owns its delegate, selection and row updates. It retains the SwiftUI content and AppKit album controls. A surviving top row keeps its within-row offset, subject to available space. If a track closes, its heading is the fallback. Reordering and playlist switches are handled separately from disclosure. No warning suppression or staged expansion is used.

Run `tests/check-playlist-table.sh` after building. The [desktop checklist](TESTING.md#build-21-playlist-table) covers remaining manual and cross-version checks. Keep the probe available for future macOS changes.

## References

- [AppKit automatic heights](https://developer.apple.com/documentation/appkit/nstableview/usesautomaticrowheights)
- [Optional outline group style](https://developer.apple.com/documentation/appkit/nsoutlineviewdelegate/outlineview(_:isgroupitem:))
- [Table update batches](https://developer.apple.com/documentation/appkit/nstableview/beginupdates())
- [Delegate height calculation and recursion precautions](https://developer.apple.com/documentation/appkit/nstableviewdelegate/tableview(_:heightofrow:))
- [Independent report of group query and automatic height interaction](https://stackoverflow.com/questions/75031949/)
