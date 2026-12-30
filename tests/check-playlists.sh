#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
build="$PWD/target/gui-build"
swiftc -swift-version 5 -parse-as-library -target "$(uname -m)-apple-macos13.0" -module-cache-path "$build/swift-cache" \
  macos/{Backend,Playlists,Player,Metadata,Artwork,Theme,AlbumMenu,SignalPath,SystemPlayback}.swift tests/PlaylistChecks.swift -o "$build/check-playlists"
"$build/check-playlists" "$build/Rust in Peace.app/Contents/Helpers/dsd-rust"
