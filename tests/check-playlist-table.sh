#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
build="$PWD/target/gui-build"
swiftc -swift-version 5 -parse-as-library -D PLAYLIST_TABLE_CHECKS \
  -target "$(uname -m)-apple-macos13.0" -module-cache-path "$build/swift-cache" \
  macos/{Backend,Playlists,Player,Metadata,Artwork,Theme,AlbumMenu,SignalPath,SystemPlayback,AlbumDrag,PlaylistTable,App}.swift \
  tests/PlaylistTableChecks.swift -o "$build/check-playlist-table"
log="$build/playlist-table.log"
"$build/check-playlist-table" "$build/Rust in Peace.app/Contents/Helpers/dsd-rust" >"$log" 2>&1 || { cat "$log"; exit 1; }
if grep -i 'reentrant operation' "$log"; then exit 1; fi
tail -1 "$log"
